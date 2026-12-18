// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Lenient deserialization helpers for files written by older or newer versions of Yoink (or by
//! hand): unknown fields are ignored, missing fields keep their defaults, and a field whose value
//! has the wrong type or an unknown enum string keeps its default without failing the rest.
//! Only a value that is not a JSON object at all fails.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// Reads the value as a JSON object. Anything else is an error.
pub(crate) fn object<'de, D: Deserializer<'de>>(d: D) -> Result<Map<String, Value>, D::Error> {
    Map::deserialize(d)
}

/// Moves `key` out of `map` into `slot` if it is present and parses as `T`; otherwise leaves the
/// slot untouched.
pub(crate) fn take<T: DeserializeOwned>(map: &mut Map<String, Value>, key: &str, slot: &mut T) {
    if let Some(v) = map.remove(key)
        && let Ok(x) = T::deserialize(v)
    {
        *slot = x;
    }
}

/// Like [`take`] for a list, but parses each element separately and drops the ones that do not
/// parse. A value that is not an array leaves the slot untouched.
pub(crate) fn take_list<T: DeserializeOwned>(
    map: &mut Map<String, Value>,
    key: &str,
    slot: &mut Vec<T>,
) {
    if let Some(Value::Array(items)) = map.remove(key) {
        *slot = items
            .into_iter()
            .filter_map(|v| T::deserialize(v).ok())
            .collect();
    }
}

/// Implements a lenient `Deserialize` for a struct that implements `Default`: every listed field
/// is read with [`take`], every field under `lists` with [`take_list`].
macro_rules! lenient_struct {
    ($ty:ident { $($field:ident),* $(,)? } $(lists { $($list:ident),* $(,)? })?) => {
        impl<'de> ::serde::Deserialize<'de> for $ty {
            fn deserialize<D: ::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> ::core::result::Result<Self, D::Error> {
                #[allow(unused_mut)]
                let mut map = $crate::lenient::object(deserializer)?;
                let mut out = <$ty as ::core::default::Default>::default();
                $( $crate::lenient::take(&mut map, stringify!($field), &mut out.$field); )*
                $($( $crate::lenient::take_list(&mut map, stringify!($list), &mut out.$list); )*)?
                Ok(out)
            }
        }
    };
}

pub(crate) use lenient_struct;
