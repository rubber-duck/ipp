//! Executed-target authoring metadata obtained from the core's canonical encoders.
//! This is export work, never a World evaluation path or a second format definition.

use ipp_core::systems::{constraints::*, data_bindings::encode_data_windows};
use ipp_core::{DynamicValue, expressions::*, services::data::*};
use std::fmt::Write as _;
use std::sync::OnceLock;

pub(crate) fn metadata() -> &'static str {
    static METADATA: OnceLock<String> = OnceLock::new();
    METADATA.get_or_init(build)
}

fn build() -> String {
    let mut out = format!(
        "{{\"expressionMagic\":{:?},\"expressionVersion\":{},\"expressionMaxBytes\":{},\"expressionMaxItems\":{},\"expressionMaxStringBytes\":{},\"driverMaxInputs\":{},",
        EXPRESSION_FORMAT_MAGIC,
        EXPRESSION_FORMAT_VERSION,
        EXPRESSION_MAX_BYTES,
        EXPRESSION_MAX_ITEMS,
        EXPRESSION_MAX_STRING_BYTES,
        EXPRESSION_DRIVER_MAX_INPUTS
    );
    for (group, tags) in [
        ("nodes", ExpressionNode::FORMAT_TAGS),
        ("unary", UnaryOperator::FORMAT_TAGS),
        ("binary", BinaryOperator::FORMAT_TAGS),
    ] {
        write!(out, r#""{group}":{{"#).unwrap();

        for (index, (name, tag)) in tags.iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write!(out, r#""{name}":{tag}"#).unwrap();
        }

        out.push_str("},");
    }

    // Window and driver metadata come from their respective target codecs.
    let count = encode_data_windows(&[DataWindow::Count(1)]).unwrap();
    let range = |anchor| {
        encode_data_windows(&[DataWindow::Range {
            column: "x".into(),
            width: 1.0,
            anchor,
        }])
        .unwrap()
    };
    let latest = range(DataWindowAnchor::Latest);
    let host = range(DataWindowAnchor::HostTime {
        units_per_second: 1.0,
    });
    let supplied = range(DataWindowAnchor::Supplied(DynamicValue::F32(1.0)));
    let driver = encode_expression_driver_inputs(&[ExpressionDriverInput {
        name: "x".into(),
        property: DriverProperty {
            component: 1,
            offset: 0,
        },
    }])
    .unwrap();
    write!(out, "\"windowHeader\":{:?},\"windowCount\":{},\"windowRange\":{},\"anchorLatest\":{},\"anchorHostTime\":{},\"anchorSupplied\":{},\"driverHeader\":{:?}}}", &count[..6], count[8], latest[8], latest[20], host[20], supplied[20], &driver[..6]).unwrap();
    out
}
