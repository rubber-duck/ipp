#version 300 es
precision highp float;
uniform vec3 u_material;
layout(location = 0) out vec4 out_color;
layout(location = 1) out vec4 ipp_receiver;

void main() {
    vec3 linear_rgb = clamp(u_material, 0.0, 1.0);
    ipp_receiver = vec4(0.0);
    out_color = vec4(linear_rgb, 1.0);
}
