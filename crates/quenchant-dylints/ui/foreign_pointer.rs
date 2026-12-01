//! A function whose signature a function pointer of another crate fixes, and
//! functions whose signature nothing outside the crate fixes.

#![feature(core_intrinsics)]
#![allow(dead_code, internal_features, specification_present)]

/// Accepted: `catch_unwind` declares `fn(*mut u8)` at this argument.
fn attempt(_data: *mut u8)
{
}

/// Accepted: `catch_unwind` declares `fn(*mut u8, *mut u8)` at this argument.
fn caught(
    _data: *mut u8,
    _payload: *mut u8,
)
{
}

/// Refused: the crate only calls it.
fn called(_data: *mut u8)
{
}

/// Refused: the field of `Some` is generic, so the pointer type is the
/// crate's own.
fn held(_data: *mut u8)
{
}

fn main()
{
    let mut data = 0_u8;
    #[allow(unsafe_safety_documentation)]
    let _caught = unsafe { core::intrinsics::catch_unwind(attempt, &raw mut data, caught) };
    called(&raw mut data);
    let _held: Option<fn(*mut u8)> = Some(held);
}
