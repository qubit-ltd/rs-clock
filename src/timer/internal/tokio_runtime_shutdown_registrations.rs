// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Defines the synchronized registry of Tokio shutdown observers.

use std::collections::HashMap;
use std::task::Waker;

/// Wakers awaiting shutdown and their registration identity source.
#[derive(Debug, Default)]
pub(crate) struct TokioRuntimeShutdownRegistrations {
    /// Whether shutdown has committed under the registration lock.
    pub(crate) closed: bool,
    /// Next unique registration identifier.
    pub(crate) next_id: u64,
    /// Current task wakers.
    pub(crate) wakers: HashMap<u64, Waker>,
}
