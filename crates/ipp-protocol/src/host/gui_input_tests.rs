use super::*;
use crate::host::{HostResponse, HostResponseBody, decode_host_response, encode_host_response};
use crate::references::WorldReference;
use crate::world::gui::GuiTarget;
use crate::world::view_queries::{CameraAttachmentReference, MAX_CAMERA_PATH_DEPTH};

fn response(depth: usize) -> HostResponse {
    let world = WorldReference {
        id: 7,
        incarnation: 8,
    };
    HostResponse {
        connection: 1,
        request_id: 2,
        body: HostResponseBody::GuiInput(GuiPhysicalResponse::Routed {
            disposition: GUI_PHYSICAL_DISPOSITION_UNHANDLED,
            applied: 0,
            rejected: 0,
            cancelled: 0,
            error: None,
            remaining: Some([0.0, 1.0]),
            native: None,
            hit: Some(GuiInputHit {
                target: GuiTarget {
                    world,
                    entity: ipp_core::EntityId::from_bits(9),
                    component: 36,
                    incarnation: 10,
                },
                path: (0..depth)
                    .map(|index| CameraAttachmentReference {
                        parent: world,
                        anchor: index as u64 + 11,
                        incarnation: 12,
                        revision: 13,
                    })
                    .collect(),
            }),
        }),
    }
}

#[test]
fn wheel_hit_round_trips_exact_lifetimes_with_or_without_consumption() {
    for depth in [0, 1, MAX_CAMERA_PATH_DEPTH] {
        for disposition in [
            GUI_PHYSICAL_DISPOSITION_ROUTED,
            GUI_PHYSICAL_DISPOSITION_UNHANDLED,
        ] {
            let mut response = response(depth);
            let HostResponseBody::GuiInput(GuiPhysicalResponse::Routed {
                disposition: value,
                remaining,
                ..
            }) = &mut response.body
            else {
                unreachable!()
            };
            *value = disposition;
            if disposition == GUI_PHYSICAL_DISPOSITION_ROUTED {
                *remaining = None;
            }
            let bytes = encode_host_response(&response).unwrap();
            assert_eq!(decode_host_response(&bytes, 1).unwrap(), response);
        }
    }
}

#[test]
fn wheel_hit_path_is_bounded_before_encoding_or_decoding_entries() {
    assert!(input_hit_size(MAX_CAMERA_PATH_DEPTH + 1).is_err());
    assert!(encode_host_response(&response(MAX_CAMERA_PATH_DEPTH + 1)).is_err());
    let bytes = encode_host_response(&response(0)).unwrap();
    for count in [1u32, MAX_CAMERA_PATH_DEPTH as u32 + 1] {
        let mut malformed = bytes.clone();
        let offset = malformed.len() - 4;
        malformed[offset..].copy_from_slice(&count.to_le_bytes());
        assert!(decode_host_response(&malformed, 1).is_err());
    }
    let mut truncated = bytes;
    truncated.pop();
    assert!(decode_host_response(&truncated, 1).is_err());
}

#[test]
fn physical_keys_are_strictly_framed_and_validate_unicode_in_both_directions() {
    fn event(character: char) -> GuiPhysicalRequest {
        GuiPhysicalRequest::Event {
            context: 9,
            input: GuiPhysicalInput::Key {
                key: GuiPhysicalKey::Character(character),
                shift: true,
            },
        }
    }

    fn decode(bytes: &[u8]) -> Result<GuiPhysicalRequest, ProtocolError> {
        Reader {
            bytes,
            at: 0,
        }
        .gui_physical_request()
    }

    // Frame length, event, context, key code, Unicode scalar and shift.
    let mut bytes = vec![
        16, 0, 0, 0, 2, 9, 0, 0, 0, 0, 0, 0, 0, 5, 13, 233, 0, 0, 0, 1,
    ];
    let mut writer = Writer::new(Vec::new());
    writer.gui_physical_request(&event('é')).unwrap();
    assert_eq!(writer.0, bytes);
    assert_eq!(decode(&bytes).unwrap(), event('é'));

    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_err());
    }

    bytes[15] = b'!';
    let error = ProtocolError::Malformed("typeahead character");
    assert_eq!(decode(&bytes).unwrap_err(), error);
    assert_eq!(writer.gui_physical_request(&event('!')).unwrap_err(), error);

    bytes[15] = b'X';
    bytes[0] += 1;
    bytes.push(0);
    assert_eq!(
        decode(&bytes),
        Err(ProtocolError::Malformed("physical input trailing bytes"))
    );
}
