pub(crate) mod writer;

pub(crate) use ::anytype::{Client as AnytypeClient, RemoteObject};

impl From<::anytype::Error> for crate::Error {
    fn from(error: ::anytype::Error) -> Self {
        match error {
            ::anytype::Error::Invalid(reason) => Self::Invalid(reason),
            ::anytype::Error::Status(status) => Self::ProviderStatus {
                provider: "Anytype",
                status,
            },
            ::anytype::Error::Http(source) => Self::Http {
                provider: "Anytype",
                source: Box::new(source),
            },
        }
    }
}
