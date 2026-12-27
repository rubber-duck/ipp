use super::*;

#[test]
fn selects_a_single_candidate_for_both_passes() {
    let mut definition = ShaderDefinition {
        required_attributes: 4,
        ..Default::default()
    };
    let mut material = PublishedCustomMaterial {
        casts_shadows: true,
        ..Default::default()
    };
    let select = |d: &ShaderDefinition, m: &PublishedCustomMaterial, a, shadow| {
        resolve(d, m, a, shadow, vec![], |_| None::<()>).map(|p| (p.blended, p.casts_shadows))
    };

    assert_eq!(select(&definition, &material, 4, true), None);
    definition.recipe.features = 16;
    assert_eq!(select(&definition, &material, 4, false), None);
    assert_eq!(select(&definition, &material, 0, true), None);
    assert_eq!(select(&definition, &material, 4, true), Some((false, true)));
    material.receives_light = true;
    assert_eq!(select(&definition, &material, 4, true), None);
    definition.recipe.features = 8;
    material.alpha_mode = 2;
    assert_eq!(
        select(&definition, &material, 4, false),
        Some((true, false))
    );
    material.alpha_mode = 0;
    material.casts_shadows = false;
    assert_eq!(
        select(&definition, &material, 4, false),
        Some((false, false))
    );
}

#[test]
fn missing_or_incompatible_inputs_choose_the_base_material() {
    let mut definition = ShaderDefinition::default();
    definition.parameters.insert("size".into(), Kind::F32);
    let mut material = PublishedCustomMaterial::default();
    let select = |m: &PublishedCustomMaterial| {
        resolve(&definition, m, 0, false, vec![[2, 0, 0, 0]], |_| None::<()>)
    };
    assert!(select(&material).is_none());
    material.properties.insert(
        "size".into(),
        PublishedMaterialProperty::Value(ipp_core::DynamicValue::I32(1)),
    );
    assert!(select(&material).is_none());
    material.properties.insert(
        "size".into(),
        PublishedMaterialProperty::Value(ipp_core::DynamicValue::F32(1.5)),
    );
    assert_eq!(
        select(&material).unwrap().values,
        [[2, 0, 0, 0], [1.5f32.to_bits(), 0, 0, 0]]
    );
}
