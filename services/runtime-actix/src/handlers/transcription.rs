use std::{borrow::Cow, ops::Range};

use actix_web::http::header::{ContentDisposition, HeaderValue};

use crate::errors::RuntimeError;

/// Keep opaque parts byte-for-byte; only the routed model field may change.
pub(crate) struct Upload<'a> {
    body: &'a [u8],
    pub(crate) content_type: &'a str,
    model: Range<usize>,
    pub(crate) requested_model: &'a str,
}

fn malformed() -> RuntimeError {
    RuntimeError::bad_request("Invalid multipart form data")
}

impl<'a> Upload<'a> {
    pub(crate) fn parse(
        body: &'a [u8],
        content_type: &'a str,
        boundary: &str,
    ) -> Result<Self, RuntimeError> {
        if boundary.is_empty() || boundary.len() > 70 {
            return Err(malformed());
        }
        let delimiter = format!("\r\n--{boundary}");
        let mut rest = body
            .strip_prefix(b"--")
            .and_then(|s| s.strip_prefix(boundary.as_bytes()))
            .ok_or_else(malformed)?;
        let mut model = None;
        let mut file = false;
        loop {
            if rest == b"--" || rest.starts_with(b"--\r\n") {
                break;
            }
            rest = rest.strip_prefix(b"\r\n").ok_or_else(malformed)?;
            let end = rest
                .windows(4)
                .position(|s| s == b"\r\n\r\n")
                .ok_or_else(malformed)?;
            let headers = rest
                .get(..end)
                .and_then(|s| std::str::from_utf8(s).ok())
                .ok_or_else(malformed)?;
            let mut disposition = None;
            for line in headers.split("\r\n") {
                let (key, value) = line.split_once(':').ok_or_else(malformed)?;
                if key.eq_ignore_ascii_case("Content-Disposition") {
                    if disposition.is_some() {
                        return Err(malformed());
                    }
                    let raw = HeaderValue::from_str(value.trim()).map_err(|_| malformed())?;
                    disposition =
                        Some(ContentDisposition::from_raw(&raw).map_err(|_| malformed())?);
                }
            }
            let name = disposition
                .as_ref()
                .filter(|d| d.is_form_data())
                .and_then(ContentDisposition::get_name)
                .ok_or_else(malformed)?;
            rest = rest.get(end + 4..).ok_or_else(malformed)?;
            let len = rest
                .windows(delimiter.len())
                .enumerate()
                .find_map(|(i, window)| {
                    if window != delimiter.as_bytes() {
                        return None;
                    }
                    let tail = rest.get(i + delimiter.len()..)?;
                    (tail.starts_with(b"\r\n") || tail == b"--" || tail.starts_with(b"--\r\n"))
                        .then_some(i)
                })
                .ok_or_else(malformed)?;
            match name {
                "model" if model.is_none() => {
                    let start = body.len() - rest.len();
                    model = Some(start..start + len);
                }
                "model" => return Err(malformed()),
                "file" => file = true,
                _ => {}
            }
            rest = rest.get(len + delimiter.len()..).ok_or_else(malformed)?;
        }
        let model =
            model.ok_or_else(|| RuntimeError::bad_request("Missing required field: model"))?;
        let requested_model = body
            .get(model.clone())
            .and_then(|s| std::str::from_utf8(s).ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RuntimeError::bad_request("Missing required field: model"))?;
        if !file {
            return Err(RuntimeError::bad_request("Missing required field: file"));
        }
        Ok(Self {
            body,
            model,
            requested_model,
            content_type,
        })
    }

    pub(crate) fn for_model(&self, model: &str) -> Cow<'_, [u8]> {
        let (before, rest) = self.body.split_at(self.model.start);
        let (original, after) = rest.split_at(self.model.len());
        if original == model.as_bytes() {
            return Cow::Borrowed(self.body);
        }
        Cow::Owned([before, model.as_bytes(), after].concat())
    }
}
