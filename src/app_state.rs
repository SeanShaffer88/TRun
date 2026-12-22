//! Catalog-scoped editing, ranking and undo. Snapshots are bounded by the catalog limits.
use crate::catalog::{Catalog, ItemKind};
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<Catalog>,
    redo: Vec<Catalog>,
}
impl UndoStack {
    pub fn apply(&mut self, current: &mut Catalog, next: Catalog) -> Result<bool, String> {
        next.validate()?;
        if *current == next {
            return Ok(false);
        }
        self.undo.push(std::mem::replace(current, next));
        if self.undo.len() > 24 {
            self.undo.remove(0);
        }
        self.redo.clear();
        Ok(true)
    }
    pub fn undo(&mut self, c: &mut Catalog) -> bool {
        if let Some(v) = self.undo.pop() {
            self.redo.push(std::mem::replace(c, v));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, c: &mut Catalog) -> bool {
        if let Some(v) = self.redo.pop() {
            self.undo.push(std::mem::replace(c, v));
            true
        } else {
            false
        }
    }
}
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query = query.to_lowercase();
    let candidate = candidate.to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    if query == candidate {
        return Some(10000);
    }
    if let Some(i) = candidate.find(&query) {
        return Some(5000 - (i.min(4096) as i32) - (candidate.len().min(1000) as i32));
    }
    let mut q = query.chars();
    let mut want = q.next();
    let mut prev = None;
    let mut score = 0;
    for (i, ch) in candidate.chars().enumerate() {
        if Some(ch) == want {
            score += if prev.is_some_and(|p| i == p + 1) {
                25
            } else {
                10
            };
            prev = Some(i);
            want = q.next();
            if want.is_none() {
                return Some(score - (candidate.len().min(1000) as i32) / 4);
            }
        }
    }
    None
}
pub fn ranked(catalog: &Catalog, query: &str, popup: bool) -> Vec<String> {
    let mut rows: Vec<_> = catalog
        .items
        .iter()
        .filter(|i| !popup || i.kind == ItemKind::App)
        .filter_map(|i| {
            let path = catalog.breadcrumb(i);
            let score = fuzzy_score(query.trim(), &i.label)
                .map(|x| x + 200)
                .into_iter()
                .chain(fuzzy_score(query.trim(), &path))
                .chain(
                    i.target
                        .as_ref()
                        .and_then(|t| fuzzy_score(query.trim(), t))
                        .map(|x| x - 100),
                )
                .max()?;
            Some((score, path, i.id.clone()))
        })
        .collect();
    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            .then_with(|| a.2.cmp(&b.2))
    });
    rows.into_iter().map(|r| r.2).collect()
}
