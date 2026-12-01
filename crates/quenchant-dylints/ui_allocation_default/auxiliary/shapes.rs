// A dependency that defines a generic enum; only its consumer is held.

/// A value or the reason it is absent.
pub enum Maybe<T, R>
{
    Absent(R),
    Present(T),
}
