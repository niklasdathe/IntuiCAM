//! Lasting IDs: UUIDs (RFC 9562), each of one kind of thing.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use uuid::{Builder, Uuid};

/// A kind of thing that has an ID.
pub trait Thing {
    /// For messages, and part of the name a first ID is made from.
    const KIND: &'static str;
}

/// The ID of a `T`. It is given once, stored, and never calculated again; its value means
/// nothing. A surface's ID does not fit where a requirement's is asked for:
///
/// ```compile_fail,E0308
/// # use intui_model::{Id, Link, Surface};
/// fn wrong(surface: Id<Surface>) -> Link {
///     Link::Constrains { requirement: surface, surface }
/// }
/// ```
pub struct Id<T>(Uuid, PhantomData<fn() -> T>);

impl<T> Id<T> {
    /// A new ID from 16 random bytes of the caller (UUID version 4): this crate has no source
    /// of chance of its own.
    #[must_use]
    pub fn random(bytes: [u8; 16]) -> Self {
        Self::from_uuid(Builder::from_random_bytes(bytes).into_uuid())
    }

    /// From a UUID that was given before.
    #[must_use]
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid, PhantomData)
    }

    #[must_use]
    pub const fn uuid(self) -> Uuid {
        self.0
    }

    /// From its text, as in a saved file: lower case, with hyphens.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let uuid = Uuid::try_parse(text).ok()?;
        (uuid.hyphenated().to_string() == text).then(|| Self::from_uuid(uuid))
    }
}

impl<T: Thing> Id<T> {
    /// The ID of something found when a file is imported for the first time (UUID version 5):
    /// the same file gives the same IDs, so that a test repeats. `place` tells the things of
    /// one kind in the file apart. From then on the stored ID counts, never this again.
    #[must_use]
    pub fn of_import(file_sha256: &[u8; 32], place: &str) -> Self {
        let file = Uuid::new_v5(&Uuid::NAMESPACE_OID, file_sha256);
        Self::from_uuid(Uuid::new_v5(
            &file,
            format!("{}/{place}", T::KIND).as_bytes(),
        ))
    }
}

// by hand: a derive would ask the same of `T`
impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<T> Eq for Id<T> {}
impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Id<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}
impl<T> Hash for Id<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
impl<T> fmt::Display for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
