//! A derive of another crate that builds a container in a crate that the rule
//! lists. The finding stands at the derive, and an expectation on the type
//! states it.

#![allow(dead_code)]

/// A type with no expectation: the finding of its derive is refused.
#[derive(clap::Subcommand)]
enum Bare
{
    /// The one command.
    Run,
}

/// A type that states the container of its derive.
#[derive(clap::Subcommand)]
#[expect(
    std_container,
    reason = "the fixture keeps one derive to test the expectation on its type"
)]
enum Stated
{
    /// The one command.
    Run,
}

fn main()
{
}
