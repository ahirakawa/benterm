//! Picks the image sequences of the kitty graphics protocol
//! (`ESC _ G ... ESC \`) out of the bytes from the program.
//!
//! The `vte` parser reads an application program command (APC) and drops
//! it, so neither parser has a use for what is inside one. [`ApcSplit`]
//! tells which bytes those are, keeps them if they are of an image, and
//! hands the sequence over when it has ended. It is made like
//! [`OscLimit`](crate::scan::OscLimit).

use crate::image_limits::{APC_BYTES, push_within};

const ESC: u8 = 0x1b;

/// An image sequence that has ended.
pub(crate) struct Apc {
    /// What came after `ESC _ G`: the control data and, after a `;`, the
    /// payload. Of a sequence that was `cut`, only the control data.
    pub(crate) body: Vec<u8>,
    /// The sequence was longer than [`APC_BYTES`].
    pub(crate) cut: bool,
}

/// What [`ApcSplit::split`] found at the start of the bytes.
pub(crate) struct Split {
    /// How many bytes the parsers are to be given.
    pub(crate) keep: usize,
    /// How many bytes after those are to be kept from the parsers.
    pub(crate) skip: usize,
    /// The image sequence that ended at the last byte kept.
    pub(crate) ended: Option<Apc>,
}

/// Follows the states of the `vte` parser as far as it takes to know
/// whether a byte is inside an APC, and must be given every byte the
/// parsers are given, in order.
#[derive(Default)]
pub(crate) struct ApcSplit {
    state: State,
    /// Whether image sequences are kept. Others are only skipped.
    collect: bool,
    /// The string being read began with `ESC _`, as an APC does. The
    /// parser drops the strings after `ESC X` and `ESC ^` the same way.
    apc: bool,
    /// The sequence being read is of an image and is kept.
    collecting: bool,
    body: Vec<u8>,
    cut: bool,
}

#[derive(Default, Clone, Copy)]
enum State {
    /// Not in an APC and not right after an ESC.
    #[default]
    Other,
    /// After an ESC, where `_` begins an APC. `ended` tells that the ESC
    /// came inside an APC, which a `\` right after it ends.
    Escape { ended: bool },
    /// In an APC or another string the parser drops, `first` before any
    /// byte of it was read.
    Apc { first: bool },
}

impl ApcSplit {
    /// Sets whether image sequences are kept and handed over.
    pub(crate) fn set_collect(&mut self, collect: bool) {
        self.collect = collect;
    }

    /// How many bytes are held for a sequence that has not ended.
    pub(crate) fn held(&self) -> usize {
        self.body.capacity()
    }

    /// Returns how many bytes at the start of `bytes` the parsers are to
    /// be given, how many after those are to be dropped, and the image
    /// sequence that ended with the bytes given. What comes after both
    /// must be passed to this method again.
    pub(crate) fn split(&mut self, bytes: &[u8]) -> Split {
        let mut read = 0;
        while read < bytes.len() {
            match self.state {
                State::Other => {
                    // All output goes through this search, which must not
                    // slow the output without images: an ESC before a byte
                    // that just ends the escape state, as nearly all are,
                    // is passed without leaving the search.
                    let after_esc = memchr::memchr_iter(ESC, &bytes[read..])
                        .map(|esc| read + esc + 1)
                        .find(|&next| {
                            !matches!(
                                bytes.get(next),
                                Some(0x20..=0x57 | 0x59..=0x5d | 0x60..=0x7e)
                            )
                        });
                    let Some(next) = after_esc else {
                        break;
                    };
                    read = next;
                    self.state = State::Escape { ended: false };
                }
                State::Escape { ended } => {
                    let byte = bytes[read];
                    read += 1;
                    if ended && byte == b'\\' {
                        self.state = State::Other;
                        return Split {
                            keep: read,
                            skip: 0,
                            ended: self.take(),
                        };
                    }
                    // Anything else leaves the APC unended.
                    self.forget();
                    self.apc = byte == b'_';
                    self.state = match byte {
                        b'_' | b'X' | b'^' => State::Apc { first: true },
                        // The parser stays in its escape state at these.
                        ESC | 0x00..=0x17 | 0x19 | 0x1c..=0x1f | 0x7f..=0xff => {
                            State::Escape { ended: false }
                        }
                        _ => State::Other,
                    };
                }
                State::Apc { first } => {
                    let end = memchr::memchr3(0x18, 0x1a, ESC, &bytes[read..]);
                    let inside = end.unwrap_or(bytes.len() - read);
                    if inside > 0 {
                        self.take_in(&bytes[read..read + inside], first);
                        self.state = State::Apc { first: false };
                        return Split {
                            keep: read,
                            skip: inside,
                            ended: None,
                        };
                    }
                    if bytes[read] == ESC {
                        self.state = State::Escape { ended: true };
                    } else {
                        // CAN and SUB cancel the sequence.
                        self.forget();
                        self.state = State::Other;
                    }
                    read += 1;
                }
            }
        }
        Split {
            keep: bytes.len(),
            skip: 0,
            ended: None,
        }
    }

    /// Keeps `inside`, bytes of an APC, if the APC is of an image.
    fn take_in(&mut self, mut inside: &[u8], first: bool) {
        if first {
            self.collecting = self.collect && self.apc && inside[0] == b'G';
            inside = &inside[1..];
        }
        if !self.collecting || self.cut {
            return;
        }
        if !push_within(&mut self.body, inside, APC_BYTES) {
            // Refused when it ends. The control data tells whom to answer.
            self.cut = true;
            let control = self.body.iter().position(|&byte| byte == b';');
            self.body.truncate(control.unwrap_or(0));
            self.body.shrink_to_fit();
        }
    }

    fn take(&mut self) -> Option<Apc> {
        let apc = Apc {
            body: std::mem::take(&mut self.body),
            cut: std::mem::take(&mut self.cut),
        };
        std::mem::take(&mut self.collecting).then_some(apc)
    }

    fn forget(&mut self) {
        self.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes the parsers are given and the bodies handed over.
    fn split_all(splitter: &mut ApcSplit, mut bytes: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let (mut kept, mut ended) = (Vec::new(), Vec::new());
        while !bytes.is_empty() {
            let split = splitter.split(bytes);
            kept.extend_from_slice(&bytes[..split.keep]);
            ended.extend(split.ended.map(|apc| apc.body));
            bytes = &bytes[split.keep + split.skip..];
        }
        (kept, ended)
    }

    fn collecting() -> ApcSplit {
        let mut splitter = ApcSplit::default();
        splitter.set_collect(true);
        splitter
    }

    #[test]
    fn the_inside_of_an_apc_is_kept_from_the_parsers() {
        let (kept, ended) = split_all(&mut collecting(), b"a\x1b_Gi=1;AAAA\x1b\\b\x1b[1mc");
        assert_eq!(kept, b"a\x1b_\x1b\\b\x1b[1mc");
        assert_eq!(ended, [b"i=1;AAAA"]);
    }

    #[test]
    fn only_image_sequences_are_handed_over() {
        let bytes = b"\x1b_other\x1b\\\x1b^Gi=1\x1b\\\x1bXGi=1\x1b\\\x1b]0;\x1b\\\x1b _G\x1b\\";
        let (kept, ended) = split_all(&mut collecting(), bytes);
        assert_eq!(
            kept,
            b"\x1b_\x1b\\\x1b^\x1b\\\x1bX\x1b\\\x1b]0;\x1b\\\x1b _G\x1b\\"
        );
        assert!(ended.is_empty());

        let (kept, ended) = split_all(&mut ApcSplit::default(), b"\x1b_Gi=1\x1b\\");
        assert_eq!(kept, b"\x1b_\x1b\\");
        assert!(ended.is_empty());
    }

    #[test]
    fn a_sequence_ends_only_at_its_terminator() {
        for cancelled in [
            &b"\x1b_Gi=1\x18\x1b\\"[..],
            b"\x1b_Gi=1\x1a\x1b\\",
            b"\x1b_Gi=1\x1b[m\x1b\\",
            b"\x1b_Gi=1\x1b\x00\\",
            b"\x1b_Gi=1\x1b\x1b\\",
        ] {
            let (_, ended) = split_all(&mut collecting(), cancelled);
            assert!(ended.is_empty(), "{cancelled:?}");
        }
        let (_, ended) = split_all(&mut collecting(), b"\x1b_Gi=1\x1b_Gi=2\x07\x1b\\");
        assert_eq!(ended, [b"i=2\x07"]);
    }

    #[test]
    fn a_sequence_that_does_not_end_holds_no_more_than_the_limit() {
        let mut splitter = collecting();
        split_all(&mut splitter, b"\x1b_Gi=7,a=T;");
        let piece = vec![b'A'; 1024 * 1024 - 1];
        for _ in 0..3 {
            split_all(&mut splitter, &piece);
            assert!(splitter.held() <= APC_BYTES);
        }
        assert!(splitter.held() > 2 * 1024 * 1024);
        for _ in 0..8 {
            split_all(&mut splitter, &piece);
            assert!(splitter.held() <= 16);
        }
        let split = splitter.split(b"\x1b\\");
        let apc = split.ended.unwrap();
        assert!(apc.cut);
        assert_eq!(apc.body, b"i=7,a=T");
        assert_eq!(splitter.held(), 0);
    }
}
