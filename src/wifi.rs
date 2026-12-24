//! How many devices are on the Wi-Fi network this PC is connected to.
//!
//! Routers have no common way to ask for their client list without signing in,
//! so the devices are found from this PC. Nothing leaves the local network and
//! no password is needed.
//!
//! * A one-byte packet to every address of the subnet makes Windows look up
//!   the hardware address behind it (ARP), which every device has to answer.
//! * Devices already known are pinged as well, because sleeping phones miss
//!   some of those lookups.
//!
//! A device wired to the same router is counted too: from here it looks the same.
//!
//! Most routers know the names devices gave when they asked for an address, and
//! tell them to anyone who asks the usual way (a reverse DNS query).

use std::collections::HashMap;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{NlnsReachable, AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};

const TICK: Duration = Duration::from_secs(5);
/// After the first full pass, later passes are spread over this many ticks.
const PASS_TICKS: usize = 6;
/// How long to look around before showing the first number.
const BASELINE: Duration = Duration::from_secs(20);
/// A device has left once nothing was heard from it for this long.
const GRACE: Duration = Duration::from_secs(150);
/// How long a new device waits for the others to be heard from again. A phone
/// that moves between 2.4 and 5 GHz can come back with another address; if one
/// device went quiet as another appeared, they are taken to be the same one.
const SETTLE: Duration = Duration::from_secs(25);
/// A pause this long between ticks means the PC slept: count from scratch.
const SLEPT: Duration = Duration::from_secs(45);

type Mac = [u8; 6];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Status {
    /// This PC is not connected to a Wi-Fi network.
    #[default]
    Off,
    Counting,
    /// Devices on the network, this PC included.
    Count(u32),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Update {
    pub status: Status,
    /// The router's address.
    pub gateway: Option<Ipv4Addr>,
    /// Set when the number just changed: (before, now).
    pub change: Option<(u32, u32)>,
    /// Who joined or left with that change, if the router told their names.
    pub who: Option<String>,
    /// Names of the other devices, as far as the router knows them.
    pub names: Vec<String>,
}

// --------------------------------------------------------------- counting

struct Device {
    mac: Mac,
    first: Duration,
    seen: Duration,
    counted: bool,
}

/// Turns "these devices answered" into a steady number. Times are measured
/// from any fixed moment, so the rules can be tested without waiting.
struct Tracker {
    start: Duration,
    devices: Vec<Device>,
    count: Option<u32>,
}

impl Tracker {
    fn new(start: Duration) -> Tracker {
        Tracker { start, devices: Vec::new(), count: None }
    }

    /// `alive`: each device heard from, and when. Returns (before, now) when
    /// the number changed.
    fn update(&mut self, now: Duration, alive: &[(Mac, Duration)]) -> Option<(u32, u32)> {
        for &(mac, at) in alive {
            match self.devices.iter_mut().find(|d| d.mac == mac) {
                Some(d) => d.seen = d.seen.max(at),
                None if now.saturating_sub(at) <= GRACE => {
                    self.devices.push(Device { mac, first: now, seen: at, counted: false })
                }
                None => {}
            }
        }
        self.devices.retain(|d| now.saturating_sub(d.seen) <= GRACE);

        let Some(before) = self.count else {
            if now.saturating_sub(self.start) >= BASELINE {
                self.devices.iter_mut().for_each(|d| d.counted = true);
                self.count = Some(self.devices.len() as u32 + 1);
            }
            return None;
        };

        while let Some(i) = self.devices.iter().position(|d| !d.counted) {
            let first = self.devices[i].first;
            // The counted device that has been silent longest since then.
            let quiet = (0..self.devices.len())
                .filter(|&k| self.devices[k].counted && self.devices[k].seen < first)
                .min_by_key(|&k| self.devices[k].seen);
            match quiet {
                None => self.devices[i].counted = true,
                Some(k) if now.saturating_sub(first) >= SETTLE => {
                    self.devices[i].counted = true;
                    self.devices.remove(k);
                }
                // Give the quiet one a little longer to answer.
                Some(_) => break,
            }
        }

        let count = self.devices.iter().filter(|d| d.counted).count() as u32 + 1;
        self.count = Some(count);
        (count != before).then_some((before, count))
    }
}

// ---------------------------------------------------------------- network

#[derive(Clone, Copy, PartialEq)]
struct Net {
    index: u32,
    ip: Ipv4Addr,
    gateway: Ipv4Addr,
    /// First and last usable address, at most 254 of them.
    first: u32,
    last: u32,
}

impl Net {
    fn new(index: u32, ip: Ipv4Addr, prefix: u8, gateway: Ipv4Addr) -> Option<Net> {
        // Larger networks are not swept whole, only the part around this PC.
        let mask = match prefix {
            0..=24 => 0xffff_ff00,
            25..=30 => u32::MAX << (32 - prefix),
            _ => return None,
        };
        let base = u32::from(ip) & mask;
        Some(Net { index, ip, gateway, first: base + 1, last: (base | !mask) - 1 })
    }

    fn contains(&self, ip: Ipv4Addr) -> bool {
        (self.first..=self.last).contains(&u32::from(ip))
    }

    /// Every address worth asking: not this PC and not the router.
    fn hosts(&self) -> Vec<Ipv4Addr> {
        (self.first..=self.last).map(Ipv4Addr::from).filter(|a| *a != self.ip && *a != self.gateway).collect()
    }
}

unsafe fn ipv4(a: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    let p = a.lpSockaddr;
    if p.is_null() || (*p).sa_family != AF_INET {
        return None;
    }
    Some(Ipv4Addr::from((*(p as *const SOCKADDR_IN)).sin_addr.S_un.S_addr.to_ne_bytes()))
}

/// The connected Wi-Fi adapter. Looked up by type rather than by route, since
/// a VPN would otherwise hide it.
fn wifi_net() -> Option<Net> {
    unsafe {
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 16 * 1024u32;
        for _ in 0..3 {
            // u64 backing store keeps the buffer aligned for the structs.
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let rc = GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(head), &mut size);
            if rc == ERROR_BUFFER_OVERFLOW.0 {
                continue;
            }
            if rc != NO_ERROR.0 {
                return None;
            }
            let mut p = head as *const IP_ADAPTER_ADDRESSES_LH;
            while let Some(a) = p.as_ref() {
                p = a.Next;
                if a.IfType != IF_TYPE_IEEE80211 || a.OperStatus != IfOperStatusUp {
                    continue;
                }
                let Some(uni) = a.FirstUnicastAddress.as_ref() else { continue };
                let Some(gw) = a.FirstGatewayAddress.as_ref() else { continue };
                let (Some(ip), Some(gateway)) = (ipv4(&uni.Address), ipv4(&gw.Address)) else { continue };
                return Net::new(a.Anonymous1.Anonymous.IfIndex, ip, uni.OnLinkPrefixLength, gateway);
            }
            return None;
        }
        None
    }
}

struct Neighbor {
    ip: Ipv4Addr,
    mac: Mac,
    /// How long ago the device last proved to be there, if Windows still
    /// considers it present.
    confirmed: Option<Duration>,
}

/// What Windows currently knows about the addresses of this network.
fn neighbors(net: &Net) -> Vec<Neighbor> {
    let mut out = Vec::new();
    unsafe {
        let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
        if GetIpNetTable2(AF_INET, &mut table) != NO_ERROR || table.is_null() {
            return out;
        }
        let rows = std::ptr::addr_of!((*table).Table) as *const MIB_IPNET_ROW2;
        for i in 0..(*table).NumEntries as usize {
            let r = &*rows.add(i);
            if r.InterfaceIndex != net.index || r.PhysicalAddressLength != 6 {
                continue;
            }
            let ip = Ipv4Addr::from(r.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes());
            let mut mac = [0u8; 6];
            mac.copy_from_slice(&r.PhysicalAddress[..6]);
            // The lowest bit of the first byte marks broadcast and multicast.
            if !net.contains(ip) || mac == [0; 6] || mac[0] & 1 != 0 {
                continue;
            }
            let confirmed =
                (r.State == NlnsReachable).then(|| Duration::from_millis(r.ReachabilityTime.LastReachable as u64));
            out.push(Neighbor { ip, mac, confirmed });
        }
        FreeMibTable(table as *const _);
    }
    out
}

fn ping(from: Ipv4Addr, to: Ipv4Addr) -> bool {
    unsafe {
        let Ok(h) = IcmpCreateFile() else { return false };
        let data = [0u8; 8];
        let mut reply = [0u64; 16];
        let n = IcmpSendEcho2Ex(
            h,
            None,
            None,
            None,
            u32::from_ne_bytes(from.octets()),
            u32::from_ne_bytes(to.octets()),
            data.as_ptr() as *const _,
            data.len() as u16,
            None,
            reply.as_mut_ptr() as *mut _,
            std::mem::size_of_val(&reply) as u32,
            1500,
        );
        let ok = n > 0 && {
            let r = &*(reply.as_ptr() as *const ICMP_ECHO_REPLY);
            // "Unreachable" replies come from this PC, not from the device.
            r.Status == IP_SUCCESS && r.Address == u32::from_ne_bytes(to.octets())
        };
        let _ = IcmpCloseHandle(h);
        ok
    }
}

// ------------------------------------------------------------------ names

/// How long the router gets to answer, and how often it is asked per device.
const NAME_WAIT: Duration = Duration::from_millis(400);
const NAME_TRIES: u32 = 3;

/// Asks the router what the device at this address calls itself.
fn ask_name(net: &Net, ip: Ipv4Addr, id: u16) -> Option<String> {
    let s = UdpSocket::bind((net.ip, 0)).ok()?;
    // Connected, so that only the router's answers are received.
    s.connect((net.gateway, 53)).ok()?;
    s.set_read_timeout(Some(NAME_WAIT)).ok()?;
    s.send(&name_query(ip, id)).ok()?;
    let mut buf = [0u8; 512];
    let n = s.recv(&mut buf).ok()?;
    name_in(&buf[..n], id)
}

fn name_query(ip: Ipv4Addr, id: u16) -> Vec<u8> {
    // No flags: the router should answer from its own list, not ask others.
    let mut q = vec![(id >> 8) as u8, id as u8, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for part in ip.octets().iter().rev().map(|o| o.to_string()).chain(["in-addr".into(), "arpa".into()]) {
        q.push(part.len() as u8);
        q.extend(part.as_bytes());
    }
    // End of the name, type PTR, class IN.
    q.extend([0, 0, 12, 0, 1]);
    q
}

/// The device name in a DNS answer. The packet comes from outside, so nothing
/// in it is taken for granted.
fn name_in(p: &[u8], id: u16) -> Option<String> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*p.get(i)?, *p.get(i + 1)?]));
    // Where a (possibly compressed) name ends.
    let skip = |mut i: usize| loop {
        match *p.get(i)? {
            0 => return Some(i + 1),
            n if n & 0xc0 == 0xc0 => return Some(i + 2),
            n => i += n as usize + 1,
        }
    };
    let is_answer = p.get(2)? & 0x80 != 0 && p.get(3)? & 0x0f == 0;
    if u16_at(0)? != id || !is_answer {
        return None;
    }
    let mut i = 12;
    for _ in 0..u16_at(4)? {
        i = skip(i)? + 4;
    }
    for _ in 0..u16_at(6)? {
        i = skip(i)?;
        let (kind, len) = (u16_at(i)?, u16_at(i + 8)?);
        i += 10;
        if kind == 12 {
            // Only the first label: the rest is the router's own domain. It
            // may point at a name earlier in the packet, but not in circles.
            for _ in 0..4 {
                let n = *p.get(i)? as usize;
                if n & 0xc0 != 0xc0 {
                    return tidy(&String::from_utf8_lossy(p.get(i + 1..i + 1 + n)?));
                }
                i = (u16_at(i)? & 0x3fff) as usize;
            }
            return None;
        }
        i += len as usize;
    }
    None
}

/// Devices choose these names themselves: keep what can be shown on one line.
fn tidy(name: &str) -> Option<String> {
    let ok = |c: &char| c.is_alphanumeric() || " -_.'()+&".contains(*c);
    let s: String = name.chars().filter(ok).take(32).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Finds the devices of one network, a step per tick.
struct Scanner {
    net: Net,
    router: Option<Mac>,
    socket: Option<UdpSocket>,
    step: usize,
    tracker: Tracker,
    /// Name, and how many times the router was asked for it.
    names: HashMap<Mac, (Option<String>, u32)>,
}

impl Scanner {
    fn new(net: Net, now: Duration) -> Scanner {
        Scanner { net, router: None, socket: UdpSocket::bind((net.ip, 0)).ok(), step: 0, tracker: Tracker::new(now), names: HashMap::new() }
    }

    fn counted(&self) -> Vec<Mac> {
        self.tracker.devices.iter().filter(|d| d.counted).map(|d| d.mac).collect()
    }

    fn names_of(&self, macs: impl Iterator<Item = Mac>) -> Vec<String> {
        let mut v: Vec<String> = macs.filter_map(|m| self.names.get(&m)?.0.clone()).collect();
        v.sort_by_key(|n| n.to_lowercase());
        v
    }

    /// The change in number, if any, and the names of who caused it.
    fn tick(&mut self, clock: &Instant) -> Option<((u32, u32), Option<String>)> {
        // Port 9 is "discard"; the packet only has to trigger the lookup.
        if let Some(s) = &self.socket {
            for (i, a) in self.net.hosts().into_iter().enumerate() {
                if self.tracker.count.is_none() || i % PASS_TICKS == self.step % PASS_TICKS {
                    let _ = s.send_to(&[0], (a, 9));
                }
            }
        }
        self.step += 1;

        let rows = neighbors(&self.net);
        if let Some(r) = rows.iter().find(|r| r.ip == self.net.gateway) {
            if self.router.is_some_and(|m| m != r.mac) {
                // Same addresses, different router: another network.
                self.tracker = Tracker::new(clock.elapsed());
            }
            self.router = Some(r.mac);
        }
        // A router can answer for several addresses, so go by its hardware address.
        let rows: Vec<Neighbor> =
            rows.into_iter().filter(|r| Some(r.mac) != self.router && r.ip != self.net.ip && r.ip != self.net.gateway).collect();

        let known = |m: Mac| self.tracker.devices.iter().any(|d| d.mac == m);
        let from = self.net.ip;
        let now = clock.elapsed();
        let mut alive: Vec<(Mac, Duration)> =
            rows.iter().filter_map(|r| Some((r.mac, now.saturating_sub(r.confirmed?)))).collect();
        alive.extend(thread::scope(|s| {
            let jobs: Vec<_> = rows
                .iter()
                .filter(|r| r.confirmed.is_some() || known(r.mac))
                .take(32)
                .map(|r| (r.mac, s.spawn(move || ping(from, r.ip))))
                .collect();
            jobs.into_iter()
                .filter_map(|(m, j)| j.join().unwrap_or(false).then(|| (m, clock.elapsed())))
                .collect::<Vec<_>>()
        }));
        self.look_up_names(&rows, &alive);

        let before = self.counted();
        let change = self.tracker.update(clock.elapsed(), &alive);
        let after = self.counted();
        let who = change.and_then(|(a, b)| {
            let (now, then) = if b > a { (&after, &before) } else { (&before, &after) };
            let names = self.names_of(now.iter().filter(|m| !then.contains(m)).copied());
            (!names.is_empty()).then(|| names.join(", "))
        });
        // Forget devices that are gone.
        let devices = &self.tracker.devices;
        self.names.retain(|m, _| devices.iter().any(|d| d.mac == *m));
        change.map(|c| (c, who))
    }

    fn look_up_names(&mut self, rows: &[Neighbor], alive: &[(Mac, Duration)]) {
        let ask: Vec<(Mac, Ipv4Addr)> = rows
            .iter()
            .filter(|r| alive.iter().any(|a| a.0 == r.mac))
            .filter(|r| self.names.get(&r.mac).is_none_or(|(name, tries)| name.is_none() && *tries < NAME_TRIES))
            .map(|r| (r.mac, r.ip))
            .take(16)
            .collect();
        let net = self.net;
        let found: Vec<(Mac, Option<String>)> = thread::scope(|s| {
            let jobs: Vec<_> = ask
                .iter()
                .map(|&(mac, ip)| {
                    // Any number will do; it only pairs answers with questions.
                    let id = std::process::id() as u16 ^ u32::from(ip) as u16 ^ self.step as u16;
                    (mac, s.spawn(move || ask_name(&net, ip, id)))
                })
                .collect();
            jobs.into_iter().map(|(m, j)| (m, j.join().unwrap_or(None))).collect()
        });
        for (mac, name) in found {
            let e = self.names.entry(mac).or_insert((None, 0));
            *e = (name, e.1 + 1);
        }
    }
}

// ----------------------------------------------------------------- thread

static WATCH: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Thread> = OnceLock::new();

/// Turns the watching on or off; while off, the thread sleeps.
pub fn watch(on: bool) {
    if WATCH.swap(on, Ordering::Relaxed) != on {
        if let Some(t) = WORKER.get() {
            t.unpark();
        }
    }
}

/// Waits the full time, or until `on` no longer holds. Being unparked is not
/// enough to stop: the scoped threads of a pass do that to this thread as they
/// finish, and without this check one pass would start right after the other.
fn rest(time: Duration, on: impl Fn() -> bool) {
    let start = Instant::now();
    while on() {
        let Some(left) = time.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) else { return };
        thread::park_timeout(left);
    }
}

/// Runs for the life of the program and reports whatever changed.
pub fn worker(report: impl Fn(Update)) {
    let _ = WORKER.set(thread::current());
    let clock = Instant::now();
    let mut scanner: Option<Scanner> = None;
    let mut last = Update::default();
    let mut ticked = clock.elapsed();
    loop {
        while !WATCH.load(Ordering::Relaxed) {
            scanner = None;
            thread::park();
        }
        let now = clock.elapsed();
        let slept = now.saturating_sub(ticked) > SLEPT;
        ticked = now;
        let (mut change, mut who) = (None, None);
        match wifi_net() {
            None => scanner = None,
            Some(net) => {
                if slept || scanner.as_ref().map(|s| s.net != net).unwrap_or(true) {
                    scanner = Some(Scanner::new(net, now));
                }
                if let Some(s) = &mut scanner {
                    if let Some((c, w)) = s.tick(&clock) {
                        (change, who) = (Some(c), w);
                    }
                }
            }
        }
        let status = match &scanner {
            None => Status::Off,
            Some(s) => s.tracker.count.map(Status::Count).unwrap_or(Status::Counting),
        };
        let names = match (&scanner, status) {
            (Some(s), Status::Count(_)) => s.names_of(s.counted().into_iter()),
            _ => Vec::new(),
        };
        let update = Update { status, gateway: scanner.as_ref().map(|s| s.net.gateway), change, who, names };
        if update != last {
            last = Update { change: None, who: None, ..update.clone() };
            report(update);
        }
        #[cfg(test)]
        tests::PASSES.fetch_add(1, Ordering::Relaxed);
        rest(TICK, || WATCH.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Mac = [2, 0, 0, 0, 0, 1];
    const B: Mac = [2, 0, 0, 0, 0, 2];
    const C: Mac = [2, 0, 0, 0, 0, 3];

    /// Feeds the tracker every 5 s from `from` to `to` and collects changes.
    fn run(t: &mut Tracker, from: u64, to: u64, macs: &[Mac]) -> Vec<(u64, u32, u32)> {
        let mut out = Vec::new();
        for s in (from..=to).step_by(5) {
            let now = Duration::from_secs(s);
            let alive: Vec<_> = macs.iter().map(|m| (*m, now)).collect();
            if let Some((a, b)) = t.update(now, &alive) {
                out.push((s, a, b));
            }
        }
        out
    }

    fn started(macs: &[Mac]) -> Tracker {
        let mut t = Tracker::new(Duration::ZERO);
        assert!(run(&mut t, 0, 30, macs).is_empty(), "the first count is not a change");
        assert_eq!(t.count, Some(macs.len() as u32 + 1));
        t
    }

    #[test]
    fn join_shows_at_once_and_leave_after_the_grace_period() {
        let mut t = started(&[A]);
        assert_eq!(run(&mut t, 35, 60, &[A, B]), [(35, 2, 3)]);
        assert_eq!(run(&mut t, 65, 400, &[A]), [(215, 3, 2)]);
    }

    #[test]
    fn a_nap_shorter_than_the_grace_period_changes_nothing() {
        let mut t = started(&[A, B]);
        assert!(run(&mut t, 35, 170, &[A]).is_empty());
        assert!(run(&mut t, 175, 400, &[A, B]).is_empty());
    }

    #[test]
    fn a_phone_changing_band_is_still_one_device() {
        let mut t = started(&[A, B]);
        // B disappears and comes back as C.
        assert!(run(&mut t, 35, 45, &[A]).is_empty());
        assert!(run(&mut t, 50, 600, &[A, C]).is_empty());
        assert_eq!(t.count, Some(3));
    }

    #[test]
    fn a_sleeper_mistaken_for_the_newcomer_is_added_back() {
        let mut t = started(&[A]);
        // A naps while B joins: first taken for the same device ...
        assert!(run(&mut t, 35, 80, &[B]).is_empty());
        // ... until A answers again.
        assert_eq!(run(&mut t, 85, 300, &[A, B]), [(85, 2, 3)]);
    }

    #[test]
    fn two_join_together() {
        let mut t = started(&[A]);
        assert_eq!(run(&mut t, 35, 300, &[A, B, C]), [(35, 2, 4)]);
    }

    #[test]
    fn sweeps_stay_inside_a_small_range() {
        let ip = |d| Ipv4Addr::new(10, 0, 7, d);
        let n = Net::new(1, ip(20), 16, ip(1)).unwrap();
        let h = n.hosts();
        assert_eq!((h.len(), h[0], h[h.len() - 1]), (252, ip(2), ip(254)));
        assert_eq!(Net::new(1, ip(20), 29, ip(17)).unwrap().hosts().len(), 4);
        assert!(Net::new(1, ip(20), 32, ip(1)).is_none());
    }

    /// An answer as routers send it: the question again, then the record,
    /// whose name points back at the question.
    fn answer(id: u16, name: &[u8]) -> Vec<u8> {
        let mut p = name_query(Ipv4Addr::new(192, 0, 2, 7), id);
        p[2] = 0x84;
        p[7] = 1;
        p.extend([0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 60, 0, name.len() as u8]);
        p.extend(name);
        p
    }

    #[test]
    fn names_are_read_from_dns_answers() {
        assert_eq!(name_in(&answer(7, b"\x0aAlex-Phone\x03lan\x00"), 7).as_deref(), Some("Alex-Phone"));
        // Someone else's answer, no answer, and an error.
        assert_eq!(name_in(&answer(7, b"\x01A\x00"), 8), None);
        assert_eq!(name_in(&name_query(Ipv4Addr::new(192, 0, 2, 7), 7), 7), None);
        let mut refused = answer(7, b"\x01A\x00");
        refused[3] = 3;
        assert_eq!(name_in(&refused, 7), None);
        // Line breaks and direction marks do not reach the screen.
        assert_eq!(name_in(&answer(7, "\u{6}A\n\u{202e}B\0".as_bytes()), 7).as_deref(), Some("AB"));
    }

    #[test]
    fn damaged_dns_answers_are_survived() {
        let good = answer(7, b"\x0aAlex-Phone\x03lan\x00");
        for n in 0..good.len() {
            let _ = name_in(&good[..n], 7);
            for v in [0, 1, 0x3f, 0xc0, 0xff] {
                let mut p = good.clone();
                p[n] = v;
                let _ = name_in(&p, 7);
            }
        }
        // A name that points at itself.
        let at = (answer(7, b"").len()) as u8;
        assert_eq!(name_in(&answer(7, &[0xc0, at]), 7), None);
    }

    /// How often the worker looked at the network.
    pub static PASSES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    #[test]
    fn finished_helper_threads_do_not_cut_the_rest_short() {
        let t = Instant::now();
        thread::current().unpark();
        rest(Duration::from_millis(120), || true);
        assert!(t.elapsed() >= Duration::from_millis(120));
        // Switched off: no waiting at all.
        rest(Duration::from_secs(60), || false);
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    /// What each step costs: `cargo test cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn cost() {
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let cpu = || unsafe {
            let (mut a, mut b, mut k, mut u) = Default::default();
            GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u).unwrap();
            let ms = |f: windows::Win32::Foundation::FILETIME| {
                (((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) as f64 / 10_000.0
            };
            ms(k) + ms(u)
        };
        let time = |name: &str, f: &mut dyn FnMut()| {
            let (t, c) = (Instant::now(), cpu());
            f();
            println!("{name:<12} {:>5} ms, {:>5.0} ms of it on the processor", t.elapsed().as_millis(), cpu() - c);
        };
        let net = wifi_net().expect("not on Wi-Fi");
        time("adapters", &mut || _ = wifi_net());
        time("neighbors", &mut || _ = neighbors(&net));
        let s = UdpSocket::bind((net.ip, 0)).unwrap();
        for _ in 0..2 {
            time("sweep of 42", &mut || {
                for a in net.hosts().into_iter().step_by(PASS_TICKS) {
                    let _ = s.send_to(&[0], (a, 9));
                }
            });
        }
        let clock = Instant::now();
        let mut s = Scanner::new(net, clock.elapsed());
        for _ in 0..3 {
            time("first ticks", &mut || _ = s.tick(&clock));
        }
        s.tracker.count = Some(1);
        for _ in 0..3 {
            time("later ticks", &mut || _ = s.tick(&clock));
        }
    }

    /// The whole watcher on the real network, printing what it reports.
    #[test]
    #[ignore]
    fn live_worker() {
        let t = Instant::now();
        thread::spawn(move || worker(move |u| println!("{:>3}s {:?} change {:?}", t.elapsed().as_secs(), u.status, (u.change, u.names.len()))));
        thread::sleep(Duration::from_secs(2));
        watch(true);
        thread::sleep(Duration::from_secs(32));
        let passes = PASSES.load(Ordering::Relaxed);
        println!("{passes} passes in 32 s");
        assert!(passes <= 8, "the worker does not rest");
    }

    /// Counts on the real network: `cargo test live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live() {
        let clock = Instant::now();
        let net = wifi_net().expect("not on Wi-Fi");
        let mut s = Scanner::new(net, clock.elapsed());
        let secs = std::env::var("SECONDS_TO_WATCH").ok().and_then(|v| v.parse().ok()).unwrap_or(45);
        while clock.elapsed() < Duration::from_secs(secs) {
            let t = Instant::now();
            let change = s.tick(&clock);
            let quiet: Vec<u64> = s.tracker.devices.iter().map(|d| (clock.elapsed() - d.seen).as_secs()).collect();
            println!(
                "{:>3}s count {:?} change {change:?} others {} silent for {quiet:?} s, tick took {} ms",
                clock.elapsed().as_secs(),
                s.tracker.count,
                quiet.len(),
                t.elapsed().as_millis()
            );
            thread::sleep(TICK);
        }
    }
}
