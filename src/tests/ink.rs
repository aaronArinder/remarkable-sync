use super::*;
use crate::fixtures::{block, erased_line, line, rm_file, varuint, RM_MAGIC};

fn error(data: &[u8]) -> String {
    match parse(data) {
        Ok(_) => panic!("expected a parse error"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn header_only_file_has_no_strokes() {
    assert!(parse(&rm_file(&[])).unwrap().is_empty());
}

#[test]
fn reads_version_2_points() {
    let data = rm_file(&[line(2, 15, 6, &[(-12.5, 30.0, 2.25), (40.0, 41.5, 3.0)])]);
    let strokes = parse(&data).unwrap();
    assert_eq!(strokes.len(), 1);
    assert_eq!((strokes[0].tool, strokes[0].color), (15, 6));
    assert_eq!(strokes[0].points, [(-12.5, 30.0, 2.25), (40.0, 41.5, 3.0)]);
}

#[test]
fn reads_version_1_points() {
    let data = rm_file(&[line(1, 4, 7, &[(1.0, 2.0, 3.3), (4.0, 5.0, 6.6)])]);
    let strokes = parse(&data).unwrap();
    assert_eq!((strokes[0].tool, strokes[0].color), (4, 7));
    assert_eq!(strokes[0].points, [(1.0, 2.0, 3.3), (4.0, 5.0, 6.6)]);
}

#[test]
fn keeps_strokes_in_file_order() {
    let data = rm_file(&[
        line(2, 1, 0, &[(0.0, 0.0, 1.0)]),
        line(2, 2, 0, &[(0.0, 0.0, 1.0)]),
        line(2, 3, 0, &[(0.0, 0.0, 1.0)]),
    ]);
    let tools: Vec<_> = parse(&data).unwrap().iter().map(|s| s.tool).collect();
    assert_eq!(tools, [1, 2, 3]);
}

#[test]
fn skips_blocks_that_are_not_lines() {
    let data = rm_file(&[
        block(1, 0x00, b"anything at all"),
        line(2, 15, 0, &[(1.0, 1.0, 1.0)]),
        block(1, 0x0a, &[]),
    ]);
    assert_eq!(parse(&data).unwrap().len(), 1);
}

#[test]
fn skips_erased_strokes() {
    let data = rm_file(&[erased_line(), line(2, 15, 0, &[(1.0, 1.0, 1.0)]), erased_line()]);
    assert_eq!(parse(&data).unwrap().len(), 1);
}

#[test]
fn accepts_a_stroke_without_points() {
    let strokes = parse(&rm_file(&[line(2, 15, 0, &[])])).unwrap();
    assert!(strokes[0].points.is_empty());
}

#[test]
fn rejects_other_versions_and_other_files() {
    let mut v5 = RM_MAGIC.to_vec();
    v5[32] = b'5';
    assert!(error(&v5).contains("not a version 6"));
    assert!(error(&[b'x'; 100]).contains("not a version 6"));
}

#[test]
fn rejects_a_short_header() {
    assert!(error(b"").contains("truncated"));
    assert!(error(&RM_MAGIC[..42]).contains("truncated"));
}

#[test]
fn rejects_a_block_longer_than_the_file() {
    let mut data = rm_file(&[]);
    data.extend(u32::MAX.to_le_bytes());
    data.extend([0, 1, 2, LINE_BLOCK]);
    assert!(error(&data).contains("truncated"));
}

#[test]
fn rejects_an_unexpected_field_tag() {
    let data = rm_file(&[block(2, LINE_BLOCK, &[0x2f, 1, 1])]);
    assert!(error(&data).contains("wanted field 1"));
}

#[test]
fn every_truncation_fails_cleanly_except_at_block_boundaries() {
    let first = line(2, 15, 0, &[(1.0, 2.0, 3.0), (4.0, 5.0, 6.0)]);
    let second = line(1, 15, 0, &[(1.0, 2.0, 3.0)]);
    let boundaries = [43, 43 + first.len(), 43 + first.len() + second.len()];
    let data = rm_file(&[first, second]);
    for end in 0..=data.len() {
        assert_eq!(parse(&data[..end]).is_ok(), boundaries.contains(&end), "cut at {end}");
    }
}

#[test]
fn corrupted_bytes_never_panic() {
    let data = rm_file(&[line(2, 15, 0, &[(1.0, 2.0, 3.0)]), erased_line()]);
    for i in 0..data.len() {
        for value in [0x00, 0x01, 0x7f, 0x80, 0xff] {
            let mut bad = data.clone();
            bad[i] = value;
            let _ = parse(&bad);
        }
    }
}

#[test]
fn varuint_round_trips() {
    for n in [0, 1, 127, 128, 300, 16_383, 16_384, u64::from(u32::MAX), u64::MAX] {
        let bytes = varuint(n);
        let mut reader = Reader(&bytes);
        assert_eq!(reader.varuint().unwrap(), n);
        assert!(reader.0.is_empty());
    }
}

#[test]
fn varuint_rejects_endless_continuation() {
    assert!(Reader(&[0x80; 11]).varuint().is_err());
    assert!(Reader(&[0x80; 3]).varuint().is_err());
}
