//! A bounded copy of a program's output: the start, the end, and one line in
//! between saying what is missing. The reader is a model, and a loop that logs
//! a hundred thousand lines is not worth its whole context.

use std::collections::VecDeque;

/// Bytes kept of one stream when the call names no limit of its own.
pub const DEFAULT_MAX: usize = 32 * 1024;
const MIN_MAX: usize = 256;

pub struct Clip {
    head: String,
    head_max: usize,
    tail: VecDeque<String>,
    tail_bytes: usize,
    tail_max: usize,
    dropped: usize,
}

impl Clip {
    pub fn new(max: usize) -> Clip {
        let max = max.max(MIN_MAX);
        // The end is where a run says how it went, so it gets the larger share.
        let head_max = max / 4;
        Clip { head: String::new(), head_max, tail: VecDeque::new(), tail_bytes: 0, tail_max: max - head_max, dropped: 0 }
    }

    pub fn line(&mut self, text: &str) {
        self.push(text);
        self.push("\n");
    }

    pub fn push(&mut self, text: &str) {
        let mut text = text;
        if self.tail.is_empty() && self.dropped == 0 {
            let cut = floor_char(text, self.head_max - self.head.len());
            self.head.push_str(&text[..cut]);
            text = &text[cut..];
        }
        if text.is_empty() {
            return;
        }
        self.tail_bytes += text.len();
        self.tail.push_back(text.to_string());
        while self.tail_bytes > self.tail_max {
            let over = self.tail_bytes - self.tail_max;
            let Some(first) = self.tail.front_mut() else { break };
            let cut = if first.len() <= over { first.len() } else { ceil_char(first, over) };
            self.tail_bytes -= cut;
            self.dropped += cut;
            if cut == first.len() {
                self.tail.pop_front();
            } else {
                first.drain(..cut);
            }
        }
    }

    pub fn finish(self) -> String {
        let mut out = self.head;
        if self.dropped > 0 {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("... [aetox-rt: {} bytes of output omitted here] ...\n", self.dropped));
        }
        for t in &self.tail {
            out.push_str(t);
        }
        out
    }
}

pub fn clip(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut c = Clip::new(max);
    c.push(&text);
    c.finish()
}

/// The last char boundary at or before `i`.
fn floor_char(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The first char boundary at or after `i`.
fn ceil_char(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_under_the_limit_is_untouched() {
        let mut c = Clip::new(1024);
        let mut want = String::new();
        for i in 0..50 {
            c.line(&format!("line {i} ไทย"));
            want.push_str(&format!("line {i} ไทย\n"));
        }
        assert!(want.len() <= 1024 && want.len() > 256);
        assert_eq!(c.finish(), want);
    }

    #[test]
    fn a_long_run_keeps_both_ends_and_counts_the_rest() {
        let mut c = Clip::new(1000);
        let mut total = 0;
        for i in 0..10_000 {
            let l = format!("line {i}");
            total += l.len() + 1;
            c.line(&l);
        }
        let out = c.finish();
        assert!(out.starts_with("line 0\n") && out.ends_with("line 9999\n"));
        assert!(out.len() < 1100);
        let n: usize = out.split("aetox-rt: ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        let marker = out.lines().find(|l| l.contains("aetox-rt: ")).unwrap().len() + 1;
        // A head cut mid-line gets a newline of its own before the marker.
        assert!((n + out.len() - marker).abs_diff(total) <= 1);
    }

    #[test]
    fn one_endless_line_is_cut_on_a_character() {
        let out = clip("ก".repeat(100_000), 1000);
        assert!(out.len() < 1100 && out.starts_with('ก') && out.ends_with('ก'));
    }
}
