#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

/// Mirrors the Go tests' `Counted` struct.
#[derive(Debug, Default)]
pub struct Counted(AtomicUsize);

impl Counted {
    pub fn new(n: usize) -> Self {
        Counted(AtomicUsize::new(n))
    }
    pub fn inc(&self) -> usize {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

macro_rules! counted {
    ($($name:ident),*) => {$(
        #[derive(Debug, Default)]
        pub struct $name(pub Counted);
        impl std::ops::Deref for $name {
            type Target = Counted;
            fn deref(&self) -> &Counted { &self.0 }
        }
    )*};
}

counted!(Foo, Bar, Baz, Bam, Boo);
