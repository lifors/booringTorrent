//! Shell requests retain the string wire format used by earlier Windows releases.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum OpenRequest {
    Torrent(PathBuf),
    Magnet(String),
}

impl OpenRequest {
    pub(crate) fn from_argument(argument: OsString) -> Result<Self> {
        if let Some(text) = argument.to_str()
            && text
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("magnet:"))
        {
            return Self::try_from(format!("magnet:{}", &text[7..]));
        }
        ensure!(!argument.is_empty(), "Пустой путь к торренту");
        Ok(Self::Torrent(std::path::absolute(argument)?))
    }
}

impl TryFrom<String> for OpenRequest {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self> {
        ensure!(
            value.len() <= 32 * 1024 && !value.contains('\0'),
            "Слишком длинный или некорректный запрос"
        );
        if value.starts_with("magnet:") {
            torrent_engine::Magnet::parse(&value)?;
            Ok(Self::Magnet(value))
        } else {
            let path = PathBuf::from(value);
            ensure!(path.is_absolute(), "Ожидался абсолютный путь к файлу");
            Ok(Self::Torrent(path))
        }
    }
}

impl From<OpenRequest> for String {
    fn from(value: OpenRequest) -> Self {
        match value {
            OpenRequest::Torrent(path) => path.to_string_lossy().into_owned(),
            OpenRequest::Magnet(uri) => uri,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_magnets_are_validated_and_preserve_query_parameters() {
        let uri = "magnet:?xt=urn:btih:0123456789012345678901234567890123456789&dn=Test%20file&tr=https%3A%2F%2Fexample.com%2Fannounce";
        let request = OpenRequest::from_argument(uri.into()).unwrap();
        assert_eq!(request, OpenRequest::Magnet(uri.into()));
        let bytes = serde_json::to_vec(&request).unwrap();
        assert_eq!(serde_json::from_slice::<String>(&bytes).unwrap(), uri);
        assert_eq!(
            serde_json::from_slice::<OpenRequest>(&bytes).unwrap(),
            request
        );
        assert!(OpenRequest::from_argument("magnet:?xt=invalid".into()).is_err());
        assert!(OpenRequest::try_from("relative.torrent".to_owned()).is_err());
        assert!(OpenRequest::try_from("x".repeat(32769)).is_err());
    }
}
