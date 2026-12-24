//! Successful source revisions, with bounded in-memory undo and redo.
pub struct History { entries: Vec<String>, cursor: usize }
impl History {
    pub fn new(source: String) -> Self { Self { entries: vec![source], cursor: 0 } }
    pub fn record(&mut self, source: &str) {
        if self.entries[self.cursor] == source { return; }
        self.entries.truncate(self.cursor+1);
        self.entries.push(source.to_owned());
        if self.entries.len()>128 { self.entries.remove(0); }
        self.cursor=self.entries.len()-1;
    }
    pub fn can_undo(&self)->bool { self.cursor>0 }
    pub fn can_redo(&self)->bool { self.cursor+1<self.entries.len() }
    pub fn undo(&mut self)->Option<String> { if !self.can_undo(){return None;} self.cursor-=1; Some(self.entries[self.cursor].clone()) }
    pub fn redo(&mut self)->Option<String> { if !self.can_redo(){return None;} self.cursor+=1; Some(self.entries[self.cursor].clone()) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn branch_and_deduplicate() {
        let mut h=History::new("a".into()); h.record("b"); h.record("b"); h.record("c");
        assert_eq!(h.undo().as_deref(),Some("b")); h.record("b");
        assert_eq!(h.redo().as_deref(),Some("c")); h.undo(); h.record("d"); assert!(!h.can_redo());
    }
    #[test] fn bounded() { let mut h=History::new("0".into()); for i in 1..200 {h.record(&i.to_string());} assert_eq!(h.entries.len(),128); }
}
