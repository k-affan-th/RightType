//! Input ordering for a pending, focus-bound text edit.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Context {
    pub window: isize,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Enqueue {
    Held,
    Full,
    FocusChanged,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Applied,
    Untouched,
    Uncertain,
}

/// An input batch with fixed capacity before dispatch. Once a native edit
/// is in flight, overflow has to wait in order with the accepted keys.
pub struct DeferredEdit<K, const N: usize> {
    context: Option<Context>,
    boundary: Option<K>,
    keys: [Option<K>; N],
    len: usize,
    overflow: Vec<K>,
}

impl<K, const N: usize> DeferredEdit<K, N> {
    pub fn new(context: Context, boundary: K) -> Self {
        assert!(N > 0, "a batch must reserve space for its boundary");
        Self {
            context: Some(context),
            boundary: Some(boundary),
            keys: [const { None }; N],
            len: 0,
            overflow: Vec::new(),
        }
    }

    pub fn enqueue(&mut self, context: Context, key: K) -> Enqueue {
        self.push(context, key, false)
    }

    /// A synchronous native edit can reenter the hook. These edges cannot
    /// overtake an edit already in progress, even when the inline batch fills.
    pub fn enqueue_in_flight(&mut self, context: Context, key: K) -> Enqueue {
        self.push(context, key, true)
    }

    fn push(&mut self, context: Context, key: K, allow_overflow: bool) -> Enqueue {
        if self.context != Some(context) {
            self.context = None;
            self.boundary = None;
            self.keys.fill_with(|| None);
            self.len = 0;
            self.overflow.clear();
            return Enqueue::FocusChanged;
        }
        if self.len == N - 1 {
            if !allow_overflow {
                return Enqueue::Full;
            }
            self.overflow.push(key);
        } else {
            self.keys[self.len] = Some(key);
            self.len += 1;
        }
        Enqueue::Held
    }

    /// Check again just before sending the replacement to the target.
    pub fn is_current(&self, context: Context) -> bool {
        self.context == Some(context)
    }

    /// The caller can abort before dispatch if this is the last free slot.
    pub fn remaining(&self) -> usize {
        N - 1 - self.len
    }

    /// Replays a boundary only when the edit is known to have left it untouched.
    pub fn complete(self, context: Context, outcome: Outcome) -> impl Iterator<Item = K> {
        let same_context = self.context == Some(context);
        self.boundary
            .filter(|_| same_context && outcome == Outcome::Untouched)
            .into_iter()
            .chain(
                self.keys
                    .into_iter()
                    .flatten()
                    .chain(self.overflow)
                    .filter(move |_| same_context),
            )
    }
}
