pub(crate) mod admin;
pub(crate) mod query;

/// Implements `From<Result<T, MinterError>>` for an endpoint's result enum, so
/// its `*_impl(..).into()` builds it. A `()` payload maps to a unit `Ok`; any
/// other goes through `Into`, which also boxes it for an `Ok(Box<T>)` variant.
macro_rules! from_result {
    ($result:ident, ()) => {
        impl From<Result<(), MinterError>> for $result {
            fn from(value: Result<(), MinterError>) -> Self {
                match value {
                    Ok(()) => Self::Ok,
                    Err(e) => Self::Err(e),
                }
            }
        }
    };
    ($result:ident, $ok:ty) => {
        impl From<Result<$ok, MinterError>> for $result {
            fn from(value: Result<$ok, MinterError>) -> Self {
                match value {
                    Ok(v) => Self::Ok(v.into()),
                    Err(e) => Self::Err(e),
                }
            }
        }
    };
}
pub(crate) use from_result;
