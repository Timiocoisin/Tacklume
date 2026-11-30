//! Lightweight command history — no full-image snapshots.

use crate::doc::{AnnotationDocument, AnnotationObject};

const DEFAULT_HISTORY_CAP: usize = 256;

#[derive(Clone, Debug)]
pub enum Command {
    Add(AnnotationObject),
    Remove {
        id: u64,
        removed: AnnotationObject,
        index: usize,
    },
    Update {
        id: u64,
        before: AnnotationObject,
        after: AnnotationObject,
    },
    Clear {
        previous: Vec<AnnotationObject>,
    },
}

impl Command {
    pub fn approx_bytes(&self) -> usize {
        match self {
            Command::Add(a) => a.approx_bytes(),
            Command::Remove { removed, .. } => removed.approx_bytes(),
            Command::Update { before, after, .. } => before.approx_bytes() + after.approx_bytes(),
            Command::Clear { previous } => previous.iter().map(|a| a.approx_bytes()).sum(),
        }
    }
}

pub struct History {
    undo: Vec<Command>,
    redo: Vec<Command>,
    pub cap: usize,
}

impl History {
    pub fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            cap: DEFAULT_HISTORY_CAP,
        }
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn history_bytes(&self) -> usize {
        self.undo.iter().chain(self.redo.iter()).map(|c| c.approx_bytes()).sum()
    }

    fn push_undo(&mut self, cmd: Command) {
        self.undo.push(cmd);
        if self.undo.len() > self.cap {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn add(&mut self, doc: &mut AnnotationDocument, ann: AnnotationObject) {
        doc.annotations.push(ann.clone());
        doc.revision += 1;
        self.push_undo(Command::Add(ann));
    }

    pub fn remove(&mut self, doc: &mut AnnotationDocument, id: u64) -> Result<(), String> {
        let index = doc.find_index(id).ok_or("not found")?;
        let removed = doc.annotations.remove(index);
        doc.revision += 1;
        self.push_undo(Command::Remove { id, removed, index });
        Ok(())
    }

    pub fn update(
        &mut self,
        doc: &mut AnnotationDocument,
        id: u64,
        after: AnnotationObject,
    ) -> Result<(), String> {
        let index = doc.find_index(id).ok_or("not found")?;
        let before = doc.annotations[index].clone();
        doc.annotations[index] = after.clone();
        doc.revision += 1;
        self.push_undo(Command::Update { id, before, after });
        Ok(())
    }

    pub fn clear(&mut self, doc: &mut AnnotationDocument) {
        let previous = std::mem::take(&mut doc.annotations);
        doc.revision += 1;
        self.push_undo(Command::Clear { previous });
    }

    pub fn undo(&mut self, doc: &mut AnnotationDocument) -> Result<(), String> {
        let cmd = self.undo.pop().ok_or("nothing to undo")?;
        match cmd {
            Command::Add(a) => {
                if let Some(i) = doc.find_index(a.annotation_id) {
                    doc.annotations.remove(i);
                }
                self.redo.push(Command::Add(a));
            }
            Command::Remove { id, removed, index } => {
                let i = index.min(doc.annotations.len());
                doc.annotations.insert(i, removed.clone());
                self.redo.push(Command::Remove { id, removed, index });
            }
            Command::Update { id, before, after } => {
                if let Some(i) = doc.find_index(id) {
                    doc.annotations[i] = before.clone();
                }
                self.redo.push(Command::Update { id, before, after });
            }
            Command::Clear { previous } => {
                doc.annotations = previous.clone();
                self.redo.push(Command::Clear { previous });
            }
        }
        doc.revision += 1;
        Ok(())
    }

    pub fn redo(&mut self, doc: &mut AnnotationDocument) -> Result<(), String> {
        let cmd = self.redo.pop().ok_or("nothing to redo")?;
        match cmd {
            Command::Add(a) => {
                doc.annotations.push(a.clone());
                self.undo.push(Command::Add(a));
            }
            Command::Remove { id, removed, index } => {
                if let Some(i) = doc.find_index(id) {
                    doc.annotations.remove(i);
                }
                self.undo.push(Command::Remove { id, removed, index });
            }
            Command::Update { id, before, after } => {
                if let Some(i) = doc.find_index(id) {
                    doc.annotations[i] = after.clone();
                }
                self.undo.push(Command::Update { id, before, after });
            }
            Command::Clear { previous } => {
                doc.annotations.clear();
                self.undo.push(Command::Clear { previous });
            }
        }
        doc.revision += 1;
        Ok(())
    }
}
