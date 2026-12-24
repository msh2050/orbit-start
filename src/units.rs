//! Unit conversion for the search box: "10 km to miles", "72 f in c".

use crate::calc;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Length,
    Mass,
    Volume,
    Area,
    Speed,
    Time,
    Data,
    Temperature,
}
use Kind::*;

/// (kind, size in the kind's base unit, name shown, accepted spellings).
/// Temperatures are handled separately and only listed here for their names.
const UNITS: [(Kind, f64, &str, &[&str]); 47] = [
    (Length, 0.001, "mm", &["mm", "millimeter", "millimeters", "millimetre", "millimetres"]),
    (Length, 0.01, "cm", &["cm", "centimeter", "centimeters", "centimetre", "centimetres", "سم"]),
    (Length, 1.0, "m", &["m", "meter", "meters", "metre", "metres", "متر"]),
    (Length, 1000.0, "km", &["km", "kilometer", "kilometers", "kilometre", "kilometres", "كم"]),
    (Length, 0.0254, "in", &["in", "inch", "inches", "انش", "بوصه"]),
    (Length, 0.3048, "ft", &["ft", "foot", "feet", "قدم"]),
    (Length, 0.9144, "yd", &["yd", "yard", "yards"]),
    (Length, 1609.344, "miles", &["mi", "mile", "miles", "ميل"]),
    (Length, 1852.0, "nautical miles", &["nmi", "nautical mile", "nautical miles"]),
    (Mass, 1e-6, "mg", &["mg", "milligram", "milligrams"]),
    (Mass, 0.001, "g", &["g", "gram", "grams", "غرام", "جرام"]),
    (Mass, 1.0, "kg", &["kg", "kilo", "kilos", "kilogram", "kilograms", "كغم", "كيلو"]),
    (Mass, 1000.0, "tonnes", &["t", "ton", "tons", "tonne", "tonnes", "طن"]),
    (Mass, 0.028349523125, "oz", &["oz", "ounce", "ounces", "اونصه"]),
    (Mass, 0.45359237, "lb", &["lb", "lbs", "pound", "pounds", "باوند"]),
    (Volume, 0.001, "ml", &["ml", "milliliter", "milliliters", "millilitre", "millilitres", "مل"]),
    (Volume, 1.0, "liters", &["l", "liter", "liters", "litre", "litres", "لتر"]),
    (Volume, 3.785411784, "US gallons", &["gal", "gallon", "gallons", "غالون"]),
    (Volume, 0.2365882365, "US cups", &["cup", "cups"]),
    (Volume, 0.01478676478125, "tablespoons", &["tbsp", "tablespoon", "tablespoons"]),
    (Volume, 0.00492892159375, "teaspoons", &["tsp", "teaspoon", "teaspoons"]),
    (Area, 1.0, "m²", &["m2", "m²", "sqm", "square meter", "square meters", "square metres", "متر مربع"]),
    (Area, 0.09290304, "ft²", &["ft2", "ft²", "sqft", "square foot", "square feet"]),
    (Area, 1e6, "km²", &["km2", "km²", "square kilometers", "square kilometres"]),
    (Area, 10_000.0, "hectares", &["ha", "hectare", "hectares", "هكتار"]),
    (Area, 4046.8564224, "acres", &["acre", "acres"]),
    (Area, 2500.0, "dunams (Iraq)", &["dunam", "dunams", "donum", "دونم"]),
    (Speed, 1.0, "m/s", &["m/s", "mps"]),
    (Speed, 1.0 / 3.6, "km/h", &["km/h", "kmh", "kph"]),
    (Speed, 0.44704, "mph", &["mph", "mi/h"]),
    (Speed, 1852.0 / 3600.0, "knots", &["kn", "knot", "knots"]),
    (Time, 0.001, "ms", &["ms", "millisecond", "milliseconds"]),
    (Time, 1.0, "seconds", &["s", "sec", "second", "seconds", "ثانيه"]),
    (Time, 60.0, "minutes", &["min", "mins", "minute", "minutes", "دقيقه"]),
    (Time, 3600.0, "hours", &["h", "hr", "hrs", "hour", "hours", "ساعه"]),
    (Time, 86400.0, "days", &["d", "day", "days", "يوم"]),
    (Time, 604800.0, "weeks", &["week", "weeks", "اسبوع"]),
    // Windows counts file sizes in steps of 1024, so this does too.
    (Data, 1.0, "bytes", &["b", "byte", "bytes"]),
    (Data, 1024.0, "KB", &["kb", "kilobyte", "kilobytes"]),
    (Data, 1048576.0, "MB", &["mb", "megabyte", "megabytes"]),
    (Data, 1073741824.0, "GB", &["gb", "gigabyte", "gigabytes"]),
    (Data, 1099511627776.0, "TB", &["tb", "terabyte", "terabytes"]),
    // Connection speeds count in bits and thousands: 100 Mbit = 12.5 million bytes.
    (Data, 125_000.0, "Mbit", &["mbit", "mbits", "megabit", "megabits"]),
    (Data, 125_000_000.0, "Gbit", &["gbit", "gbits", "gigabit", "gigabits"]),
    (Temperature, 0.0, "°C", &["c", "°c", "celsius", "ميويه"]),
    (Temperature, 0.0, "°F", &["f", "°f", "fahrenheit", "فهرنهايت"]),
    (Temperature, 0.0, "K", &["k", "kelvin"]),
];

fn find(name: &str) -> Option<usize> {
    let name = name.trim();
    UNITS.iter().position(|u| u.3.contains(&name))
}

/// Splits "12.5 km" into the number (a calculation is fine too) and the unit.
fn amount(s: &str) -> Option<(f64, usize)> {
    let s = s.trim();
    // The unit starts at the first letter that leaves a valid number before it.
    s.char_indices().skip(1).find_map(|(i, _)| {
        let unit = find(&s[i..])?;
        let v = calc::eval(s[..i].trim())?;
        v.is_finite().then_some((v, unit))
    })
}

/// Converts a query already passed through `text::fold`. Returns the result
/// and the whole statement: ("6.2137 miles", "10 km = 6.2137 miles").
pub fn convert(q: &str) -> Option<(String, String)> {
    let ((v, from), to) = [" to ", " الي ", " in ", " = "].iter().find_map(|sep| {
        let (a, b) = q.rsplit_once(sep)?;
        Some((amount(a)?, find(b)?))
    })?;
    let (a, b) = (&UNITS[from], &UNITS[to]);
    if a.0 != b.0 || from == to {
        return None;
    }
    let r = if a.0 == Temperature {
        let celsius = match a.2 {
            "°F" => (v - 32.0) / 1.8,
            "K" => v - 273.15,
            _ => v,
        };
        match b.2 {
            "°F" => celsius * 1.8 + 32.0,
            "K" => celsius + 273.15,
            _ => celsius,
        }
    } else {
        v * a.1 / b.1
    };
    let result = format!("{} {}", number(r), b.2);
    Some((result.clone(), format!("{} {} = {result}", number(v), a.2)))
}

/// Six significant digits are plenty here; tiny results keep theirs.
fn number(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return calc::fmt(v);
    }
    let digits = 5 - v.abs().log10().floor() as i32;
    let p = 10f64.powi(digits.clamp(0, 12));
    calc::fmt((v * p).round() / p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::fold;

    fn c(q: &str) -> Option<String> {
        convert(&fold(q)).map(|r| r.0)
    }

    #[test]
    fn converts() {
        assert_eq!(c("10 km to miles").as_deref(), Some("6.21371 miles"));
        assert_eq!(c("72f in c").as_deref(), Some("22.2222 °C"));
        assert_eq!(c("-40 C to F").as_deref(), Some("-40 °F"));
        assert_eq!(c("5 in to cm").as_deref(), Some("12.7 cm"));
        assert_eq!(c("5 in in cm").as_deref(), Some("12.7 cm"));
        assert_eq!(c("2 GB to MB").as_deref(), Some("2,048 MB"));
        assert_eq!(c("1.5*2 kg to lb").as_deref(), Some("6.61387 lb"));
        assert_eq!(c("1 m to km").as_deref(), Some("0.001 km"));
        assert_eq!(convert("1 week to days").unwrap().1, "1 weeks = 7 days");
    }

    #[test]
    fn converts_arabic() {
        assert_eq!(c("١٠ كم إلى ميل").as_deref(), Some("6.21371 miles"));
        assert_eq!(c("٣ ساعة الى دقيقة").as_deref(), Some("180 minutes"));
    }

    #[test]
    fn leaves_other_queries_alone() {
        for q in ["10 km", "word to pdf", "10 km to kg", "to", " in ", "how to", "10 to miles", "km to miles", "1 m to m"] {
            assert_eq!(c(q), None, "{q}");
        }
    }

    #[test]
    fn every_spelling_can_be_typed() {
        for u in &UNITS {
            for s in u.3 {
                assert_eq!(fold(s), *s, "unreachable spelling");
                assert_eq!(UNITS.iter().filter(|o| o.3.contains(s)).count(), 1, "{s} is ambiguous");
            }
        }
    }
}
