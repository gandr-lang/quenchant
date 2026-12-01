//! A method of a trait of another crate under an attribute macro of another
//! crate. The enforcing backend of `spec` moves the body into a closure whose
//! return type is the signature's, so the trait object of the signature
//! stands in the body too. Both are the trait's, so they are accepted. A free
//! function of the same signature is refused.

use std::error::Error;
use std::fmt::Display;

use anodized::spec;

#[derive(Debug)]
struct Wrapped(std::fmt::Error);

impl Display for Wrapped
{
    fn fmt(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result
    {
        self.0.fmt(formatter)
    }
}

impl Error for Wrapped
{
    #[spec(ensures: |cause| cause.is_some())]
    fn source(&self) -> Option<&(dyn Error + 'static)>
    {
        Some(&self.0)
    }
}

#[spec(ensures: |cause| cause.is_some())]
fn source(wrapped: &Wrapped) -> Option<&(dyn Error + 'static)>
{
    Some(&wrapped.0)
}

fn main()
{
    let wrapped = Wrapped(std::fmt::Error);
    let _cause = wrapped.source().is_some();
    let _free = source(&wrapped).is_some();
}
