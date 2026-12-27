use std::cell::Cell;
use std::rc::Rc;

use crate::translation::unsupported::{refuse, Failure, Result};

const MAX_WORK: usize = 1 << 26;
const MAX_DEPTH: usize = 600;

#[derive(Clone)]
pub struct Budget {
    left: Rc<Cell<Option<usize>>>,
    depth: Rc<Cell<usize>>,
    what: &'static str,
}

impl Budget {
    pub fn new(what: &'static str) -> Self {
        Budget {
            left: Rc::new(Cell::new(Some(MAX_WORK))),
            depth: Rc::default(),
            what,
        }
    }

    pub fn left(&self) -> usize {
        self.left.get().unwrap_or_default()
    }

    pub fn nested<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let depth = self.depth.get();

        if depth >= MAX_DEPTH {
            return refuse("the expressions are nested too deep");
        }

        self.depth.set(depth + 1);

        let result = action();

        self.depth.set(depth);

        result
    }

    pub fn spend(&self, work: usize) -> Result<()> {
        self.left.set(self.left.get().and_then(|left| left.checked_sub(work)));

        match self.left.get() {
            Some(_) => Ok(()),
            None => Err(Failure::broken(format!("the {} is too large", self.what))),
        }
    }
}
