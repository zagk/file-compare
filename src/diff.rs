//! 비교 모델 (텍스트 라인 diff / 바이트 diff)
//!
//! UI와 분리된 순수 로직이라 단위 테스트가 가능하다.

use std::time::Duration;

use similar::{DiffOp, TextDiff};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowKind {
    Equal,
    Changed,
    Removed,
    Added,
}

#[derive(Clone, Debug)]
pub struct DiffRow {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: RowKind,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DiffStats {
    pub equal: usize,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
}

pub struct TextCompare {
    pub left_lines: Vec<String>,
    pub right_lines: Vec<String>,
    pub rows: Vec<DiffRow>,
    pub stats: DiffStats,
    /// 행 수 제한에 걸려 뒤쪽이 잘렸는지
    pub truncated: bool,
    /// 차이가 있는 행 인덱스 (필터용)
    pub diff_rows: Vec<usize>,
}

const MAX_TEXT_ROWS: usize = 60_000;

/// 두 문자열을 라인 단위로 비교한다. (라인 끝 개행/CR은 무시하고 내용만 비교)
pub fn compare_text(left: &str, right: &str) -> TextCompare {
    let left_lines: Vec<String> = left.lines().map(str::to_owned).collect();
    let right_lines: Vec<String> = right.lines().map(str::to_owned).collect();

    let left_refs: Vec<&str> = left_lines.iter().map(String::as_str).collect();
    let right_refs: Vec<&str> = right_lines.iter().map(String::as_str).collect();

    let mut config = TextDiff::configure();
    config.timeout(Duration::from_millis(2500));
    let diff = config.diff_slices(&left_refs, &right_refs);

    let mut rows: Vec<DiffRow> = Vec::new();
    let mut stats = DiffStats::default();
    let mut diff_rows: Vec<usize> = Vec::new();
    let mut truncated = false;

    'outer: for op in diff.ops() {
        match *op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for k in 0..len {
                    if rows.len() >= MAX_TEXT_ROWS {
                        truncated = true;
                        break 'outer;
                    }
                    rows.push(DiffRow {
                        left: Some(old_index + k),
                        right: Some(new_index + k),
                        kind: RowKind::Equal,
                    });
                    stats.equal += 1;
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for k in 0..old_len {
                    if rows.len() >= MAX_TEXT_ROWS {
                        truncated = true;
                        break 'outer;
                    }
                    diff_rows.push(rows.len());
                    rows.push(DiffRow {
                        left: Some(old_index + k),
                        right: None,
                        kind: RowKind::Removed,
                    });
                    stats.removed += 1;
                }
            }
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for k in 0..new_len {
                    if rows.len() >= MAX_TEXT_ROWS {
                        truncated = true;
                        break 'outer;
                    }
                    diff_rows.push(rows.len());
                    rows.push(DiffRow {
                        left: None,
                        right: Some(new_index + k),
                        kind: RowKind::Added,
                    });
                    stats.added += 1;
                }
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let paired = old_len.min(new_len);
                let max_len = old_len.max(new_len);
                for k in 0..max_len {
                    if rows.len() >= MAX_TEXT_ROWS {
                        truncated = true;
                        break 'outer;
                    }
                    let l = (k < old_len).then_some(old_index + k);
                    let r = (k < new_len).then_some(new_index + k);
                    let kind = match (l.is_some(), r.is_some()) {
                        (true, true) => RowKind::Changed,
                        (true, false) => RowKind::Removed,
                        _ => RowKind::Added,
                    };
                    diff_rows.push(rows.len());
                    rows.push(DiffRow {
                        left: l,
                        right: r,
                        kind,
                    });
                    if k < paired {
                        stats.changed += 1;
                    } else if l.is_some() {
                        stats.removed += 1;
                    } else {
                        stats.added += 1;
                    }
                }
            }
        }
    }

    TextCompare {
        left_lines,
        right_lines,
        rows,
        stats,
        truncated,
        diff_rows,
    }
}

pub struct ByteCompare {
    pub left: Vec<u8>,
    pub right: Vec<u8>,
    /// 미리보기로 실제 비교한 바이트 수
    pub preview_len: usize,
    /// 파일이 미리보기 한도보다 커서 잘렸는지
    pub truncated: bool,
    /// 미리보기 구간에서 서로 다른 바이트 수
    pub diff_bytes: usize,
    /// 미리보기 구간에서 처음으로 다른 위치 (절대 오프셋)
    pub first_diff: Option<u64>,
    /// 16바이트 단위 행 수
    pub rows: usize,
    /// 차이가 있는 행 인덱스 (필터용)
    pub diff_rows: Vec<usize>,
}

pub const HEX_BYTES_PER_ROW: usize = 16;

/// 미리보기 바이트끼리 비교한다. 전체 동일 여부는 해시로 판단한다.
pub fn compare_bytes(left: &[u8], right: &[u8], left_len: u64, right_len: u64) -> ByteCompare {
    let n = left.len().min(right.len());
    let mut first_diff: Option<u64> = None;
    let mut diff_bytes = 0usize;
    let mut diff_rows: Vec<usize> = Vec::new();

    for i in 0..n {
        if left[i] != right[i] {
            diff_bytes += 1;
            if first_diff.is_none() {
                first_diff = Some(i as u64);
            }
            let row = i / HEX_BYTES_PER_ROW;
            if diff_rows.last().copied() != Some(row) {
                diff_rows.push(row);
            }
        }
    }

    if left.len() != right.len() {
        diff_bytes += left.len().max(right.len()) - n;
        if first_diff.is_none() {
            first_diff = Some(n as u64);
        }
        let start = n / HEX_BYTES_PER_ROW;
        let end = (left.len().max(right.len()) - 1) / HEX_BYTES_PER_ROW;
        for row in start..=end {
            if diff_rows.last().copied() != Some(row) {
                diff_rows.push(row);
            }
        }
    }

    let truncated = left_len > left.len() as u64 || right_len > right.len() as u64;
    let max_len = left.len().max(right.len());
    let rows = max_len.div_ceil(HEX_BYTES_PER_ROW);

    ByteCompare {
        left: left.to_vec(),
        right: right.to_vec(),
        preview_len: max_len,
        truncated,
        diff_bytes,
        first_diff,
        rows,
        diff_rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_change_and_insert() {
        let cmp = compare_text("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(cmp.stats.equal, 2);
        assert_eq!(cmp.stats.changed, 1);
        assert_eq!(cmp.stats.added, 1);
        assert_eq!(cmp.rows.len(), 4);
        assert_eq!(cmp.diff_rows, vec![1, 3]);
    }

    #[test]
    fn text_delete() {
        let cmp = compare_text("x\ny\nz\n", "x\nz\n");
        assert_eq!(cmp.stats.removed, 1);
        assert_eq!(cmp.stats.equal, 2);
        assert_eq!(cmp.stats.changed, 0);
        assert_eq!(cmp.rows.len(), 3);
    }

    #[test]
    fn text_ignores_crlf() {
        let cmp = compare_text("a\r\nb\r\n", "a\nb\n");
        assert_eq!(cmp.stats.changed, 0);
        assert_eq!(cmp.stats.equal, 2);
    }

    #[test]
    fn byte_preview_diff() {
        let cmp = compare_bytes(b"abcdef", b"abcXef", 6, 6);
        assert_eq!(cmp.diff_bytes, 1);
        assert_eq!(cmp.first_diff, Some(3));
        assert_eq!(cmp.rows, 1);
        assert_eq!(cmp.diff_rows, vec![0]);
    }

    #[test]
    fn byte_preview_length_diff() {
        let cmp = compare_bytes(b"abc", b"abcdef", 3, 6);
        assert_eq!(cmp.diff_bytes, 3);
        assert_eq!(cmp.first_diff, Some(3));
        assert!(!cmp.truncated);
    }
}
