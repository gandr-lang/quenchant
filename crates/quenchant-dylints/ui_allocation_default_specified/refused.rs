//! A held function under an attribute macro of another crate. The enforcing
//! backend of `spec` moves the body into a closure that its wrapper calls, and
//! the refusal still names the call in the body that allocates.

use anodized::spec;

#[spec(ensures: |count| count == images.len())]
fn grown(
    images: &mut Vec<u32>,
    count: usize,
) -> usize
{
    images.resize(count, 0);
    images.len()
}

fn plain(
    images: &mut Vec<u32>,
    count: usize,
) -> usize
{
    images.resize(count, 0);
    images.len()
}

fn main()
{
    let mut images = Vec::new();
    let _grown = grown(&mut images, 2);
    let _plain = plain(&mut images, 3);
}
