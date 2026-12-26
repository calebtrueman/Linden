//! Where the icons on the desktop are.
use std::collections::{HashMap, HashSet};

/// Column and row.
pub type Cell = (i32, i32);

/// A place for each of these, on a desktop with that many columns and rows. Those the user has put somewhere stay
/// there; the others fill the free places from the top left, column by column.
pub fn arrange(names: &[String], kept: &HashMap<String, Cell>, cols: i32, rows: i32) -> Vec<Cell> {
    let rows = rows.max(1);
    let mut taken = HashSet::new();
    let mut out: Vec<Option<Cell>> = names.iter().map(|n| kept.get(n).copied().filter(|c| c.0 >= 0 && c.1 >= 0 && c.0 < cols && c.1 < rows && taken.insert(*c))).collect();
    let mut free = (0..).map(|i| (i / rows, i % rows)).filter(|c| !taken.contains(c));
    out.iter_mut().for_each(|c| {
        if c.is_none() {
            *c = free.next();
        }
    });
    out.into_iter().flatten().collect()
}
/// Move some of them by that many cells. Whoever is in the way makes room; nothing leaves the desktop.
pub fn shift(names: &[String], at: &[Cell], moved: &[usize], by: Cell, cols: i32, rows: i32) -> HashMap<String, Cell> {
    let mut taken = HashSet::new();
    let mut out = HashMap::new();
    for &i in moved {
        let to = ((at[i].0 + by.0).clamp(0, cols.max(1) - 1), (at[i].1 + by.1).clamp(0, rows.max(1) - 1));
        if taken.insert(to) {
            out.insert(names[i].clone(), to);
        }
    }
    for (i, n) in names.iter().enumerate().filter(|(i, _)| !moved.contains(i)) {
        if taken.insert(at[i]) {
            out.insert(n.clone(), at[i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| i.to_string()).collect()
    }
    #[test]
    fn free_places_are_filled_column_by_column() {
        assert_eq!(arrange(&names(4), &HashMap::new(), 5, 3), [(0, 0), (0, 1), (0, 2), (1, 0)]);
        let kept = HashMap::from([("3".to_string(), (0, 0)), ("1".to_string(), (9, 9))]);
        assert_eq!(arrange(&names(4), &kept, 5, 3), [(0, 1), (0, 2), (1, 0), (0, 0)]);
    }
    #[test]
    fn two_never_share_a_place() {
        let kept = HashMap::from([("0".to_string(), (2, 2)), ("1".to_string(), (2, 2))]);
        assert_eq!(arrange(&names(2), &kept, 5, 3), [(2, 2), (0, 0)]);
        let at = [(0, 0), (0, 1), (0, 2)];
        let after = shift(&names(3), &at, &[0], (0, 1), 5, 3);
        assert_eq!(after.get("0"), Some(&(0, 1)));
        // It has lost its place and gets a new one.
        assert_eq!(after.get("1"), None);
        assert_eq!(arrange(&names(3), &after, 5, 3), [(0, 1), (0, 0), (0, 2)]);
    }
    #[test]
    fn nothing_leaves_the_desktop() {
        let after = shift(&names(1), &[(1, 1)], &[0], (-7, 40), 5, 3);
        assert_eq!(after["0"], (0, 2));
    }
}
