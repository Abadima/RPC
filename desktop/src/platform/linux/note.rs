//! Names the program and its version inside the ELF, as a `.note.package` note
//! (the packaging metadata convention systemd and Fedora read). `readelf -n`
//! shows it, and so do crash reports from `coredumpctl`. It is allocated, so
//! `strip` keeps it, and `SHF_GNU_RETAIN` keeps the linker from dropping it.

/// The note's JSON text.
const JSON: &str = concat!(
    r#"{"type":"binary","name":""#,
    env!("CARGO_PKG_NAME"),
    r#"","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""}"#
);
/// The text and its NUL, padded to the 4 bytes a note's pieces come in.
const DESC_LEN: usize = (JSON.len() + 1).next_multiple_of(4);
/// "FDO", its NUL, then the header's three words, then the text.
const LEN: usize = 12 + 4 + DESC_LEN;
/// The note type the convention picked.
const TYPE: u32 = 0xcafe_1a7e;

/// Notes are read in 4-byte words, so the section has to start on one.
#[repr(C, align(4))]
struct Aligned([u8; LEN]);

const fn note() -> Aligned {
    let mut bytes = [0u8; LEN];
    let words = [4u32, JSON.len() as u32 + 1, TYPE];
    let mut at = 0;
    while at < words.len() {
        let word = words[at].to_ne_bytes();
        let mut byte = 0;
        while byte < 4 {
            bytes[at * 4 + byte] = word[byte];
            byte += 1;
        }
        at += 1;
    }
    bytes[12] = b'F';
    bytes[13] = b'D';
    bytes[14] = b'O';
    let json = JSON.as_bytes();
    let mut at = 0;
    while at < json.len() {
        bytes[16 + at] = json[at];
        at += 1;
    }
    Aligned(bytes)
}

#[used]
#[unsafe(link_section = ".note.package")]
static NOTE: Aligned = note();

#[cfg(test)]
mod tests {
    use super::*;

    fn word(at: usize) -> u32 {
        u32::from_ne_bytes(NOTE.0[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn is_a_well_formed_note() {
        assert_eq!(word(0), 4, "the owner is \"FDO\" and its NUL");
        assert_eq!(&NOTE.0[12..16], b"FDO\0");
        assert_eq!(word(8), 0xcafe_1a7e);
        let size = word(4) as usize;
        assert_eq!(NOTE.0[16 + size - 1], 0, "the text ends with a NUL");
        assert_eq!(
            NOTE.0.len(),
            16 + size.next_multiple_of(4),
            "padded to 4 bytes"
        );
        assert!(NOTE.0[16 + size..].iter().all(|byte| *byte == 0));
        assert_eq!(std::mem::align_of::<Aligned>(), 4);
    }

    #[test]
    fn names_this_program_and_version() {
        let size = word(4) as usize;
        let text = std::str::from_utf8(&NOTE.0[16..16 + size - 1]).unwrap();
        let json: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(json["name"], env!("CARGO_PKG_NAME"));
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["type"], "binary");
    }
}
