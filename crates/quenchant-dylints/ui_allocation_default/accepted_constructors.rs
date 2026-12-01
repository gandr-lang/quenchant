// aux-build: shapes.rs
//! A constructor builds its value from its arguments and allocates nothing,
//! also where the build holds no body for it: a variant of a generic enum of
//! another crate, handed to `map_or` as a function, and the `Err` of `core`
//! that the adapters of a chained iterator build behind their closures.

extern crate shapes;

use shapes::Maybe;

fn found(value: Option<u32>) -> Maybe<u32, u8>
{
    value.map_or(Maybe::Absent(0), Maybe::Present)
}

fn chained(
    slots: &Vec<u32>,
    start: usize,
) -> bool
{
    slots
        .iter()
        .chain(slots)
        .skip(start)
        .take_while(|slot| **slot != 0)
        .any(|slot| *slot == 3)
}

fn main()
{
    drop(found(Some(1)));
    let _three = chained(&Vec::new(), 0);
}
