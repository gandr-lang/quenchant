// rustc-env:CARGO_MANIFEST_DIR=/checkout/head
//! Outside the default, a function whose body hash differs from the base's
//! record, or that the base's record lacks, is held; one whose hash is the
//! base's is not. This crate's text is the same as the base fixture's, so
//! its records are the base of that fixture. The two build under two manifest
//! directories, and `located` reads its own, so its hash holds no path.
//! `commanded` holds a `Command`, which `clap` re-exports from `clap_builder`.
//! This crate alone declares `clap_builder`, which loads it first and moves
//! the path that `Command` prints by, and moves no hash.

extern crate clap_builder;

fn kept(values: &mut Vec<u32>)
{
    values.push(1);
}

fn changed(values: &mut Vec<u32>)
{
    values.push(2);
}

fn fresh(values: &mut Vec<u32>)
{
    values.push(3);
}

fn commanded(commands: &mut Vec<clap::Command>)
{
    commands.push(clap::Command::new("kept"));
}

fn main()
{
    let mut values = Vec::new();
    kept(&mut values);
    changed(&mut values);
    fresh(&mut values);
    let mut directories = Vec::new();
    located(&mut directories);
    let mut commands = Vec::new();
    commanded(&mut commands);
    read(&mut values, &Pair::default());
    carried(&mut values, &new_home::Carried::default());
}

fn located(directories: &mut Vec<&'static str>)
{
    directories.push(env!("CARGO_MANIFEST_DIR"));
}

// `read` reads the field `second` of `Pair`. The head adds the field `added`
// before it, so the index of `second` moves and its name does not: the hash
// of `read` is the base's.
#[derive(Default)]
#[expect(dead_code, reason = "the fixture reads one field")]
struct Pair
{
    added: u32,
    first: u32,
    second: u32,
}

fn read(
    values: &mut Vec<u32>,
    pair: &Pair,
)
{
    values.push(pair.second);
}

// `carried` reads the field `value` of `Carried`. The base declares `Carried`
// in the module `old_home`, and the head in `new_home`, so the path that names
// it moves and the hash of `carried` and of `main` does not.
mod new_home
{
    #[derive(Default)]
    pub struct Carried
    {
        pub value: u32,
    }
}

fn carried(
    values: &mut Vec<u32>,
    carried: &new_home::Carried,
)
{
    values.push(carried.value);
}
