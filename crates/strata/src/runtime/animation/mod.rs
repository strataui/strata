//! CSS keyframe animations, transitions, view transitions, and scroll animations.

mod apply;
mod identity;
mod lifecycle;
mod sync;

#[cfg(test)]
mod tests;

pub(crate) use identity::blueprint_node_identity_hash;
