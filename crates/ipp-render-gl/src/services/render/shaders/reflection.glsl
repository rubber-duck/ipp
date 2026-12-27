// Signed octahedral encoding in RGBA8. Map zero exactly to byte 128 so
// horizontal and vertical faces have no spurious grazing-angle tilt.
vec4 ippReceiver(vec3 normal, float roughness, float strength) {
    float size = dot(abs(normal), vec3(1.0));
    if (size < 1e-6) return vec4(0.0);
    vec3 n = normal / size;
    vec2 xy = n.z >= 0.0 ? n.xy : (1.0 - abs(n.yx)) * mix(vec2(-1.0), vec2(1.0), step(vec2(0.0), n.xy));
    return clamp(vec4((xy * 127.0 + 128.0) / 255.0, roughness, strength), 0.0, 1.0);
}
