//! Paired binary codecs. A declaration gives the encoded field order once.
//! Fields name Reader/Writer methods. Options carry one boolean and lists carry
//! an explicitly bounded u32 count. Domain validation stays in the owning lane.

macro_rules! read_field {
    ($r:ident, [pair $item:ident]) => {
        [$r.$item()?, $r.$item()?]
    };
    ($r:ident, [option $item:tt]) => {
        if $r.boolean()? {
            Some(read_field!($r, $item))
        } else {
            None
        }
    };
    ($r:ident, [list $item:tt; $max:expr]) => {{
        let count = $r.count($max)?;
        let mut items = Vec::new();

        for _ in 0..count {
            items.push(read_field!($r, $item));
        }

        items
    }};
    ($r:ident, [$read:ident, $write:ident]) => {
        $read($r)?
    };
    ($r:ident, $name:ident) => {
        $r.$name()?
    };
}

macro_rules! write_field {
    ($w:ident, $value:expr, [pair $item:ident]) => {
        for item in $value {
            $w.$item(*item)?;
        }
    };
    ($w:ident, $value:expr, [option $item:tt]) => {{
        $w.u8(u8::from(($value).is_some()))?;

        if let Some(item) = $value {
            write_field!($w, item, $item);
        }
    }};
    ($w:ident, $value:expr, [list $item:tt; $max:expr]) => {{
        $w.count(($value).len(), $max)?;

        for item in $value {
            write_field!($w, item, $item);
        }
    }};
    ($w:ident, $value:expr, [$read:ident, $write:ident]) => {
        $write($w, $value)?
    };
    ($w:ident, $value:expr, u8) => {
        $w.u8(*$value)?
    };
    ($w:ident, $value:expr, u16) => {
        $w.u16(*$value)?
    };
    ($w:ident, $value:expr, u32) => {
        $w.u32(*$value)?
    };
    ($w:ident, $value:expr, u64) => {
        $w.u64(*$value)?
    };
    ($w:ident, $value:expr, f32) => {
        $w.f32(*$value)?
    };
    ($w:ident, $value:expr, f64) => {
        $w.f64(*$value)?
    };
    ($w:ident, $value:expr, boolean) => {
        $w.u8(u8::from(*$value))?
    };
    ($w:ident, $value:expr, text) => {
        $w.string($value)?
    };
    ($w:ident, $value:expr, world_reference) => {
        $w.world_reference(*$value)?
    };
    ($w:ident, $value:expr, $name:ident) => {
        $w.$name($value)?
    };
}

macro_rules! wire_record {
    ($vis:vis $method:ident: $ty:ident { $($field:ident: $codec:tt),+ $(,)? }
        $(check $check:ident;)?
    ) => {
        impl $crate::codec::Reader<'_> {
            $vis fn $method(&mut self) -> Result<$ty, $crate::ProtocolError> {
                let value = $ty {
                    $($field: read_field!(self, $codec),)+
                };

                $($check(&value)?;)?
                Ok(value)
            }
        }

        impl $crate::codec::Writer {
            $vis fn $method(&mut self, value: &$ty) -> Result<(), $crate::ProtocolError> {
                $($check(value)?;)?
                $(write_field!(self, &value.$field, $codec);)+
                Ok(())
            }
        }
    };
}

macro_rules! wire_enum {
    ($vis:vis $method:ident: $ty:ident $(<$lt:lifetime>)? {
        $($tag:ident => $variant:ident $(($payload:tt))? $({ $($field:ident: $codec:tt),+ $(,)? })?;)+
    }
        $(invalid $reason:literal;)?
        $(reject $pattern:pat => $detail:literal;)?
        $(check $check:ident;)?
    ) => {
        impl<'wire> $crate::codec::Reader<'wire> {
            $vis fn $method(&mut self) -> Result<$ty $(<$lt>)?, $crate::ProtocolError> {
                let value = match self.u8()? {
                    $(
                        $tag => $ty::$variant $( (read_field!(self, $payload)) )?
                            $({ $($field: read_field!(self, $codec),)+ })?,
                    )+
                    other => return Err(wire_enum!(@unknown other $(, $reason)?)),
                };

                $($check(&value)?;)?
                Ok(value)
            }
        }

        impl $crate::codec::Writer {
            $vis fn $method $(<$lt>)? (&mut self, value: &$ty $(<$lt>)?) -> Result<(), $crate::ProtocolError> {
                $($check(value)?;)?

                match value {
                    $(
                        $ty::$variant $( (wire_enum!(@bind payload, $payload)) )? $({ $($field,)+ })? => {
                            self.u8($tag)?;
                            $(write_field!(self, payload, $payload);)?
                            $($(write_field!(self, $field, $codec);)+)?
                        }
                    )+
                    $($pattern => return Err($crate::ProtocolError::Malformed($detail)),)?
                }

                Ok(())
            }
        }
    };
    (@bind $name:ident, $codec:tt) => { $name };
    (@unknown $tag:ident) => { $crate::ProtocolError::Unsupported($tag) };
    (@unknown $tag:ident, $reason:literal) => {{
        let _ = $tag;
        $crate::ProtocolError::Malformed($reason)
    }};
}
