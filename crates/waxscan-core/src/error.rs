use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    // The cause is exposed through `source()`, not repeated in the message,
    // so error chains print each layer once.
    #[error("cannot decode image")]
    Image(#[from] image::ImageError),

    #[error("cannot decode HEIC image: {0}")]
    Heic(String),

    /// The file is a format this build cannot read.
    #[error("{0}")]
    Unsupported(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("http request failed")]
    Http(#[from] reqwest::Error),

    /// The remote API answered with a non-success status.
    #[error("{service} API returned {status}: {body}")]
    Api {
        service: &'static str,
        status: u16,
        body: String,
    },

    /// The remote API answered 2xx but the payload is not what we expect.
    #[error("unexpected response from {service}: {message}")]
    Unexpected {
        service: &'static str,
        message: String,
    },
}
