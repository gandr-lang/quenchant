// Accepted: a filtered collect, a `retain` that is not the binding's next use,
// a binding that a value moves into, and `retain` methods the lint does not
// price.
#![allow(dead_code, unused_variables)]

// Accepted: the filtered collect copies only what it keeps.
fn collected(shadowed: &[u32]) -> Vec<u32>
{
    shadowed
        .iter()
        .filter(|shadow| *shadow % 2 == 0)
        .copied()
        .collect()
}

// Accepted: a use between the clone and the `retain` can need the whole.
fn used_between(values: &Vec<u32>) -> (usize, Vec<u32>)
{
    let mut kept = values.clone();
    let whole = kept.len();
    kept.retain(|value| *value > 3);
    (whole, kept)
}

// Accepted: a value moved into the binding is not copied.
fn moved(values: Vec<u32>) -> Vec<u32>
{
    let mut kept = values;
    kept.retain(|value| *value > 3);
    kept
}

// Accepted: a value made by a call is not a copy of a collection.
fn made() -> Vec<u32>
{
    let mut kept = (0 .. 10).collect::<Vec<u32>>();
    kept.retain(|value| *value > 3);
    kept
}

// Accepted: a `retain` in a branch runs on only some paths.
fn branched(
    values: &Vec<u32>,
    filter: bool,
) -> Vec<u32>
{
    let mut kept = values.clone();
    if filter {
        kept.retain(|value| *value > 3);
    }
    kept
}

// Accepted: a parameter was not cloned here.
fn parameter(values: &mut Vec<u32>)
{
    values.retain(|value| *value > 3);
}

struct Pool
{
    members: Vec<u32>,
}

impl Clone for Pool
{
    fn clone(&self) -> Self
    {
        Self {
            members: self.members.clone(),
        }
    }
}

impl Pool
{
    fn retain(
        &mut self,
        keep: impl Fn(&u32) -> bool,
    )
    {
        self.members.retain(|member| keep(member));
    }
}

// Accepted: a local type's `retain` is not a standard collection's.
fn local_type(pool: &Pool) -> Pool
{
    let mut kept = pool.clone();
    kept.retain(|member| *member > 3);
    kept
}

fn main()
{
}
