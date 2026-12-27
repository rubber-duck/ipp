#version 450
layout(location=0) in vec2 vertex_local;
layout(location=1) flat in uint slot;
layout(set=0,binding=0) readonly buffer Paths { vec4 paths[]; };
layout(location=0) out float coverage;

vec4 record_at(uint i) {
    return paths[i];
}

// IPP_PATH_COVERAGE

void main() {
    coverage = path_coverage(slot, vertex_local, 3.0, 0.0, dFdx(vertex_local), dFdy(vertex_local));
}
