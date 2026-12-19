//! Record boundaries, borrowing and failure recovery.
use rstui_data::{DataError, JsonLines};
use std::io::{BufReader, Read};

#[test]
fn borrowed_values_cross_tiny_reads_and_skip_blank_lines() {
    let input = "\"a\"\n \r\n\"日本\"\r\n\"z\"";
    let mut reader = JsonLines::new(BufReader::with_capacity(1, input.as_bytes()), 8)
        .with_total_limit(input.len());
    assert_eq!(reader.line_number(), 0);
    assert_eq!(reader.read::<&str>().unwrap(), Some("a"));
    assert_eq!(reader.read::<&str>().unwrap(), Some("日本"));
    assert_eq!(reader.line_number(), 3);
    assert_eq!(reader.read::<&str>().unwrap(), Some("z"));
    assert!(reader.read::<&str>().unwrap().is_none());
    assert_eq!(reader.line_number(), 4);
}

#[test]
fn malformed_records_are_recoverable_but_overflow_stops_at_the_read_budget() {
    let mut data = &b"bad\n1\n12345678901234\n2\n"[..];
    {
        let mut reader = JsonLines::new(&mut data, 3);
        assert!(matches!(reader.read::<i32>(), Err(DataError::Json(_))));
        assert_eq!(reader.line_number(), 1);
        assert_eq!(reader.read::<i32>().unwrap(), Some(1));
        assert!(matches!(
            reader.read::<i32>(),
            Err(DataError::TooLarge { limit: 3 })
        ));
        assert_eq!(reader.line_number(), 3);
        assert_eq!(reader.read::<i32>().unwrap(), None);
    }
    assert_eq!(data, b"678901234\n2\n");
    let mut reader = JsonLines::new(&b"10\n20\n"[..], 2).with_total_limit(5);
    assert_eq!(reader.read::<i32>().unwrap(), Some(10));
    assert!(matches!(
        reader.read::<i32>(),
        Err(DataError::TooLarge { limit: 5 })
    ));
    assert_eq!(reader.read::<i32>().unwrap(), None);
}

#[test]
fn empty_unterminated_and_escaped_values_have_explicit_bounds() {
    for bytes in ["12", "12\n", "12\r\n"] {
        let mut ok = JsonLines::new(bytes.as_bytes(), 2);
        assert_eq!(ok.read::<u32>().unwrap(), Some(12));
        let mut short = JsonLines::new(bytes.as_bytes(), 1);
        assert!(matches!(
            short.read::<u32>(),
            Err(DataError::TooLarge { limit: 1 })
        ));
    }
    let mut empty = JsonLines::new(&b"\r\n\n"[..], 0);
    assert_eq!(empty.read::<u8>().unwrap(), None);
    let mut escaped = JsonLines::new(&b"\"ab\\ncd\"\n"[..], usize::MAX);
    assert_eq!(escaped.read::<String>().unwrap().unwrap(), "ab\ncd");
}

#[test]
fn an_interrupted_record_is_never_parsed_as_a_prefix() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("lost connection"))
        }
    }
    let mut reader = JsonLines::new(BufReader::new((&b"1\n2"[..]).chain(Broken)), 256);
    assert_eq!(reader.read::<u8>().unwrap(), Some(1));
    assert!(matches!(reader.read::<u8>(), Err(DataError::Io(_))));
    assert_eq!(reader.read::<u8>().unwrap(), None);
}
