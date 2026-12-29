//! Bounded development channel for client-managed local browser pages.
//! Input has already passed through the client's exclusive GUI subscription.

/// One request on the current presentation connection.
#[derive(Debug)]
pub enum NativeHtmlCommand<'a> {
    /// Bind one relative file under the Host's configured page directory.
    Register {
        /// Nonzero handle allocated by this connection.
        id: u32,
        /// Relative local page path.
        page: &'a str,
    },
    /// Withdraw this connection's registration.
    Release(u32),
    /// Deliver an event to a uniquely resolved page.
    Input {
        /// Connection-local registration handle.
        id: u32,
        /// Event from the page's GUI subscription.
        event: NativeHtmlInput<'a>,
    },
    /// Retrieve pending page events.
    Poll,
    /// Revoke all registrations when the presentation socket closes.
    Disconnect,
}

/// Input carried by the local development channel.
#[derive(Debug)]
pub enum NativeHtmlInput<'a> {
    /// Pointer movement, activation or scrolling.
    Pointer {
        /// Move, down, up and wheel are numbered 1 through 4.
        kind: u8,
        /// Primary, secondary or auxiliary button, numbered from zero.
        button: u32,
        /// Page-local logical x and y followed by horizontal and vertical scroll.
        values: [f64; 4],
    },
    /// A physical key press, separate from committed text.
    Key {
        /// Windows virtual key code used by the native HTML client.
        code: u32,
        /// Shift, control, alt and command flags in CEF EventFlags positions.
        modifiers: u32,
    },
    /// Committed UTF-8 text.
    Text(&'a str),
    /// End the page's focus and any pending drag.
    Blur,
}

impl<'a> NativeHtmlCommand<'a> {
    /// Validate one bounded message. Only socket teardown can submit a disconnect.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, String> {
        let (header, data) = bytes
            .split_at_checked(5)
            .ok_or("Truncated native HTML command")?;
        let id = u32::from_le_bytes(header[1..].try_into().unwrap());

        match header[0] {
            1 if id != 0 => Ok(Self::Register {
                id,
                page: text(data)?,
            }),
            2 if id != 0 && data.is_empty() => Ok(Self::Release(id)),
            3 if id != 0 => Ok(Self::Input {
                id,
                event: NativeHtmlInput::decode(data)?,
            }),
            4 if id == 0 && data.is_empty() => Ok(Self::Poll),
            _ => Err("Invalid native HTML command".into()),
        }
    }
}

fn text(bytes: &[u8]) -> Result<&str, String> {
    if bytes.contains(&0) {
        return Err("NUL in native HTML string".into());
    }

    std::str::from_utf8(bytes).map_err(|error| error.to_string())
}

impl<'a> NativeHtmlInput<'a> {
    fn decode(bytes: &'a [u8]) -> Result<Self, String> {
        let (data, suffix) = bytes
            .split_at_checked(41)
            .ok_or("Truncated native HTML input")?;
        let a = u32::from_le_bytes(data[1..5].try_into().unwrap());
        let b = u32::from_le_bytes(data[5..9].try_into().unwrap());
        let values = std::array::from_fn(|i| {
            f64::from_le_bytes(data[9 + i * 8..17 + i * 8].try_into().unwrap())
        });

        if values
            .iter()
            .any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
        {
            return Err("Invalid native HTML input coordinates".into());
        }

        match data[0] {
            kind @ 1..=4 if a <= 2 && suffix.is_empty() => Ok(Self::Pointer {
                kind,
                button: a,
                values,
            }),
            5 if suffix.is_empty() => Ok(Self::Key {
                code: a,
                modifiers: b,
            }),
            6 => Ok(Self::Text(text(suffix)?)),
            7 if a == 0 && suffix.is_empty() => Ok(Self::Blur),
            _ => Err("Invalid native HTML input".into()),
        }
    }
}

/// Append one client event to a poll reply.
pub fn append_event(bytes: &mut Vec<u8>, id: u32, kind: u32, text: &str) {
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_or_malformed_input_before_native_dispatch() {
        let mut bytes = [0u8; 46];
        bytes[0] = 3;
        bytes[1] = 1;
        bytes[5] = 4;
        assert!(NativeHtmlCommand::decode(&bytes).is_ok());

        for end in 0..bytes.len() {
            assert!(NativeHtmlCommand::decode(&bytes[..end]).is_err());
        }

        for value in [f64::NAN, f64::INFINITY, -1_000_001.0] {
            bytes[14..22].copy_from_slice(&value.to_le_bytes());
            assert!(NativeHtmlCommand::decode(&bytes).is_err());
        }
    }

    #[test]
    fn requires_scoped_ids_and_native_strings() {
        for invalid in [
            &[1, 0, 0, 0, 0, b'x'][..],
            &[1, 1, 0, 0, 0, 0],
            &[1, 1, 0, 0, 0, 0xff],
            &[4, 1, 0, 0, 0],
            &[5, 0, 0, 0, 0],
        ] {
            assert!(NativeHtmlCommand::decode(invalid).is_err());
        }
    }
}
