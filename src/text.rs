//! Minimal editable text buffer (search box, notes, calculator) and the
//! letter folding that search uses.

/// One character as search sees it. Arabic letters that are often typed one
/// for the other become the same letter; vowel marks and stretching vanish.
fn fold_char(c: char, out: &mut String) {
    match c {
        'أ' | 'إ' | 'آ' | 'ٱ' => out.push('ا'),
        'ى' | 'ئ' => out.push('ي'),
        'ؤ' => out.push('و'),
        'ة' => out.push('ه'),
        '\u{0640}' | '\u{064B}'..='\u{0652}' | '\u{0670}' => {}
        _ => {
            for l in ascii_digit(c).to_lowercase() {
                out.push(l);
            }
        }
    }
}

/// Arabic and Persian digits and number signs as their ASCII counterparts.
pub fn ascii_digit(c: char) -> char {
    match c {
        '٠'..='٩' => (b'0' + (c as u32 - '٠' as u32) as u8) as char,
        '۰'..='۹' => (b'0' + (c as u32 - '۰' as u32) as u8) as char,
        '٫' => '.',
        '٬' => ',',
        '٪' => '%',
        _ => c,
    }
}

/// Text in the form names and queries are compared in.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        fold_char(c, &mut out);
    }
    out
}

/// UTF-16 range (start, length) of a folded query inside a title as displayed.
pub fn find_folded(title: &str, q: &str) -> Option<(u32, u32)> {
    let mut folded = String::with_capacity(title.len());
    // For every title character: where it starts, folded and in UTF-16.
    let mut starts = Vec::with_capacity(title.len() + 1);
    let mut at = 0u32;
    for c in title.chars() {
        starts.push((folded.len(), at));
        fold_char(c, &mut folded);
        at += c.len_utf16() as u32;
    }
    starts.push((folded.len(), at));
    let from = folded.find(q)?;
    let to = from + q.len();
    let start = starts.iter().rev().find(|s| s.0 <= from)?.1;
    // Marks on the last letter belong to it, so stop at the next letter.
    let next = starts.iter().find(|s| s.0 >= to)?.0;
    let end = starts.iter().rev().find(|s| s.0 == next)?.1;
    Some((start, end.saturating_sub(start)))
}

#[derive(Default, Clone)]
pub struct TextField {
    pub text: String,
    /// Caret position as a byte offset into `text` (always on a char boundary).
    pub caret: usize,
    pub multiline: bool,
}

impl TextField {
    pub fn new(text: &str, multiline: bool) -> Self {
        TextField { text: text.to_string(), caret: text.len(), multiline }
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
    }
    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.caret = self.text.len();
    }
    pub fn insert(&mut self, c: char) {
        if c == '\n' && !self.multiline {
            return;
        }
        self.text.insert(self.caret, c);
        self.caret += c.len_utf8();
    }
    pub fn insert_str(&mut self, s: &str) {
        for c in s.chars() {
            if c == '\r' {
                continue;
            }
            if c == '\n' && !self.multiline {
                self.insert(' ');
            } else if c == '\n' || !c.is_control() {
                self.insert(c);
            }
        }
    }
    fn prev(&self) -> usize {
        self.text[..self.caret].char_indices().last().map(|(i, _)| i).unwrap_or(0)
    }
    fn next(&self) -> usize {
        self.text[self.caret..].chars().next().map(|c| self.caret + c.len_utf8()).unwrap_or(self.caret)
    }
    pub fn backspace(&mut self) {
        if self.caret > 0 {
            let p = self.prev();
            self.text.replace_range(p..self.caret, "");
            self.caret = p;
        }
    }
    pub fn delete(&mut self) {
        let n = self.next();
        if n > self.caret {
            self.text.replace_range(self.caret..n, "");
        }
    }
    pub fn left(&mut self) {
        self.caret = self.prev();
    }
    pub fn right(&mut self) {
        self.caret = self.next();
    }
    pub fn home(&mut self) {
        self.caret = self.text[..self.caret].rfind('\n').map(|i| i + 1).unwrap_or(0);
    }
    pub fn end(&mut self) {
        self.caret = self.text[self.caret..].find('\n').map(|i| self.caret + i).unwrap_or(self.text.len());
    }
    /// Caret position in UTF-16 code units (what DirectWrite expects).
    pub fn caret_utf16(&self) -> u32 {
        self.text[..self.caret].encode_utf16().count() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding() {
        assert_eq!(fold("أحمد"), fold("احمد"));
        assert_eq!(fold("مكتبة"), fold("مكتبه"));
        assert_eq!(fold("مُحَمَّد"), "محمد");
        assert_eq!(fold("Report ٢٠٢٦"), "report 2026");
        assert_eq!(find_folded("My Report", "rep"), Some((3, 3)));
        assert_eq!(find_folded("ملف أحمد", "احمد"), Some((4, 4)));
        assert_eq!(find_folded("مُحَمَّد", "محم"), Some((0, 7)));
        assert_eq!(find_folded("مُحَمَّدٌ", "محمد"), Some((0, 9)));
        // Lowercase forms of a different length, and characters outside the BMP.
        assert_eq!(find_folded("İx", "x"), Some((1, 1)));
        assert_eq!(find_folded("😀 note", "note"), Some((3, 4)));
        assert_eq!(find_folded("abc", "z"), None);
    }

    #[test]
    fn editing_unicode() {
        let mut t = TextField::new("", false);
        t.insert_str("مرحبا a");
        assert_eq!(t.text, "مرحبا a");
        t.left();
        t.left();
        t.backspace();
        assert_eq!(t.text, "مرحب a");
        t.home();
        t.delete();
        assert_eq!(t.text, "رحب a");
        t.end();
        assert_eq!(t.caret, t.text.len());
        t.insert('\n');
        assert_eq!(t.text, "رحب a");
    }
}
