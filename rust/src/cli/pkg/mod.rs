//! The installer (internal/pkg): packuments, resolution, the lockfile, the
//! linked node_modules and the lifecycle scripts the caller names.

pub mod link;
pub mod lock;
pub mod registry;
pub mod resolve;
pub mod scripts;
pub mod workspace;
