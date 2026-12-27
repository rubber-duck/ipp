// The second attachment is enabled only during the camera's opaque pass.
// Store an octahedral World normal, perceptual roughness and reflection gain.
layout(location = 1) out vec4 ipp_receiver;
uniform bool u_ipp_hdr;
uniform bool u_ipp_mirror;
uniform highp sampler2D u_texture;
uniform mat4 u_ipp_inverse;
uniform vec3 u_ipp_plane;
vec3 ipp_emission = vec3(0.0);

void ippSetEmission(vec3 radiance) {
    ipp_emission = max(radiance, vec3(0.0));
}

// REFLECTION_RECEIVER
void ippSetReflection(vec3 normal, float roughness, float strength) {
    ipp_receiver = ippReceiver(normal, roughness, strength);
}

// A mirrored fragment belongs only on its own exposed horizontal receiver.
// Reconstruct both heights from the same camera, including orthographic views.
float ippPlanarFade() {
    vec2 uv = gl_FragCoord.xy * u_ipp_plane.xy;
    float depth = texture(u_texture, uv).r;
    vec4 receiver = u_ipp_inverse * vec4(vec3(uv, depth) * 2.0 - 1.0, 1.0);
    vec4 image = u_ipp_inverse * vec4(vec3(uv, gl_FragCoord.z) * 2.0 - 1.0, 1.0);
    float h = u_ipp_plane.z - image.y / image.w;
    float dy = receiver.y / receiver.w - u_ipp_plane.z;
    float tolerance = 0.004 + min(0.08, fwidth(dy));
    if (depth >= 1.0 || abs(dy) > tolerance || h < -0.002) discard;
    return exp(-0.45 * max(h, 0.0));
}
