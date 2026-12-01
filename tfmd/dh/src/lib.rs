// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The SD hashed file, read only: the primary header, the hash that places a record in a group,
//! and the whole-file reader that `tfmd conv` and `tfmd dump --sd` use. tfmd itself neither
//! writes nor reads hashed files any more (its databases are SQLCipher files, see `store`).

pub mod hash;
pub mod header;
pub mod order;
pub mod read;
