/// A cell in the terminal buffer: absolute line index and column.
pub type CellPos = (usize, u16);

/// Mouse selection, both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: CellPos,
    pub head: CellPos,
}

impl Selection {
    pub fn ordered(&self) -> (CellPos, CellPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Selected columns `from..to` on `line`, given the terminal width.
    pub fn columns_on(&self, line: usize, cols: u16) -> Option<(u16, u16)> {
        let (start, end) = self.ordered();
        if line < start.0 || line > end.0 {
            return None;
        }
        let from = if line == start.0 { start.1 } else { 0 };
        let to = if line == end.0 {
            end.1.saturating_add(1).min(cols)
        } else {
            cols
        };
        (from < to).then_some((from, to))
    }
}

/// Bounds of the whitespace-delimited word at `col`, as inclusive columns.
pub fn word_bounds(chars: &[bool], col: u16) -> (u16, u16) {
    let col = (col as usize).min(chars.len().saturating_sub(1));
    if !chars.get(col).copied().unwrap_or(false) {
        return (col as u16, col as u16);
    }
    let start = chars[..col].iter().rposition(|w| !w).map_or(0, |i| i + 1);
    let end = chars[col..]
        .iter()
        .position(|w| !w)
        .map_or(chars.len(), |i| col + i)
        - 1;
    (start as u16, end as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_backwards_drags_and_splits_by_line() {
        let sel = Selection {
            anchor: (5, 3),
            head: (3, 7),
        };
        assert_eq!(sel.ordered(), ((3, 7), (5, 3)));
        assert_eq!(sel.columns_on(3, 10), Some((7, 10)));
        assert_eq!(sel.columns_on(4, 10), Some((0, 10)));
        assert_eq!(sel.columns_on(5, 10), Some((0, 4)));
        assert_eq!(sel.columns_on(6, 10), None);
    }

    #[test]
    fn finds_words() {
        let chars: Vec<bool> = "ab cde f".chars().map(|c| c != ' ').collect();
        assert_eq!(word_bounds(&chars, 4), (3, 5));
        assert_eq!(word_bounds(&chars, 7), (7, 7));
        assert_eq!(word_bounds(&chars, 2), (2, 2));
    }
}
