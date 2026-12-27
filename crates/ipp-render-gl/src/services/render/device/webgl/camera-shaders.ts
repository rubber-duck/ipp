/** Scene-linear fullscreen passes. Depth remains in GL's [0,1] range until unprojection. */
export const triangle = `#version 300 es
out vec2 uv;
void main() {
  uv = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}`;

const fragment = `#version 300 es
precision highp float;
precision highp sampler2D;
in vec2 uv;
out vec4 color;
uniform sampler2D source;
`;

// Trace against the opaque publication only. Reconstruct the incident ray
// from two depths so perspective and orthographic cameras share the pass.
export const reflections =
  fragment +
  `
uniform sampler2D depthMap, receiver;
uniform mat4 clip, inverseClip;

vec3 unproject(vec2 p, float depth) {
  vec4 v = inverseClip * vec4(vec3(p, depth) * 2.0 - 1.0, 1.0);
  return v.xyz / v.w;
}

vec3 normalOf(vec2 enc) {
  vec2 p = (enc * 255.0 - 128.0) / 127.0;
  vec3 n = vec3(p, 1.0 - abs(p.x) - abs(p.y));
  n.xy -= clamp(-n.z, 0.0, 1.0) * mix(vec2(-1.0), vec2(1.0), step(vec2(0.0), n.xy));
  return normalize(n);
}

void main() {
  color = vec4(0.0);
  vec4 material = texture(receiver, uv);
  if (material.a < 0.002 || material.b > 0.93) return;
  float z = texture(depthMap, uv).r;
  vec3 p = unproject(uv, z);
  vec3 incident = normalize(unproject(uv, 0.75) - unproject(uv, 0.0));
  vec3 n = normalOf(material.xy);
  if (dot(n,incident) >= -0.015) return;
  vec3 ray = reflect(incident, n);
  vec2 pixel = 1.0 / vec2(textureSize(source, 0));
  float footprint = length(unproject(uv + vec2(pixel.x, 0.0), z) - p);
  vec4 origin = clip * vec4(p + n * (footprint * 0.65), 1.0);
  vec4 delta = clip * vec4(ray * footprint, 0.0);
  // Increasing stride covers a long distance while preserving contact detail.
  float previous = 0.0;
  for (int i = 1; i <= 28; i++) {
    float stepPixels = float(i) * (1.25 + float(i) * 0.32);
    vec4 q = origin + delta * stepPixels;
    if (q.w <= 0.0) return;
    vec3 screen = q.xyz / q.w * 0.5 + 0.5;
    if (any(lessThanEqual(screen, vec3(0.0))) || any(greaterThanEqual(screen, vec3(1.0)))) return;
    float surface = texture(depthMap, screen.xy).r;
    if (screen.z > surface) {
      // Refine the first crossing and reject jumps through silhouettes.
      float hi = stepPixels;
      for (int j = 0; j < 5; j++) {
        float mid = (previous + hi) * 0.5;
        q = origin + delta * mid;
        vec3 s = q.xyz / q.w * 0.5 + 0.5;
        if (s.z > texture(depthMap, s.xy).r) hi = mid;
        else previous = mid;
      }
      q = origin + delta * hi;
      screen = q.xyz / q.w * 0.5 + 0.5;
      vec3 hit = unproject(screen.xy, texture(depthMap, screen.xy).r);
      float miss = length(hit - (p + ray * footprint * hi)) / footprint;
      vec2 edge = min(screen.xy, 1.0 - screen.xy);
      float fade = smoothstep(0.0, 0.045, min(edge.x, edge.y));
      fade *= 1.0 - smoothstep(1.5, 5.0, miss);
      fade *= 1.0 - smoothstep(70.0, 280.0, hi);
      color = vec4(texture(source, screen.xy).rgb * fade, 1.0);
      return;
    }
    previous = stepPixels;
  }
}`;

export const combine =
  fragment +
  `
uniform sampler2D receiver, traced, planar;
uniform float gain;
vec3 filtered(sampler2D image, vec2 radius) {
  vec3 mid = texture(image, uv).rgb;
  vec2 crossAxis = vec2(radius.x, -radius.y);
  return mid * 0.4 + (texture(image, uv + radius).rgb + texture(image, uv - radius).rgb
    + texture(image, uv + crossAxis).rgb + texture(image, uv - crossAxis).rgb) * 0.15;
}
void main() {
  color = texture(source, uv);
  vec4 surface = texture(receiver, uv);
  if (surface.a <= 0.0) return;
  vec2 radius = (0.25 + 2.5 * surface.b) / vec2(textureSize(traced, 0));
  vec3 reflected = filtered(traced, radius) + filtered(planar, radius);
  color.rgb += reflected * (surface.a * gain * (1.0 - surface.b * surface.b));
}`;

// Extract before averaging so a subpixel spark survives downsampling.
export const highlight =
  fragment +
  `
vec3 bright(vec2 offset) {
  vec3 c = texture(source, uv + offset).rgb;
  float peak = max(c.r, max(c.b, c.g));
  // Reserve broad glow for HDR energy. Unit-range UI whites should
  // only receive a very narrow halo on devices with float color targets.
  return c * (0.10 * smoothstep(0.68, 1.0, peak) + 0.90 * smoothstep(0.98, 1.60, peak));
}
void main() {
  vec2 d = 0.5 / vec2(textureSize(source, 0));
  vec2 e = vec2(-d.x, d.y);
  color = vec4((bright(d) + bright(-d) + bright(e) + bright(-e)) * 0.25, 1.0);
}`;

export const blur =
  fragment +
  `
uniform vec2 axis;
void main() {
  vec2 d = axis / vec2(textureSize(source, 0));
  vec3 c = texture(source, uv).rgb * 0.227027;
  c += (texture(source, uv + d * 1.384615).rgb + texture(source, uv - d * 1.384615).rgb) * 0.316216;
  c += (texture(source, uv + d * 3.230769).rgb + texture(source, uv - d * 3.230769).rgb) * 0.070270;
  color = vec4(c, 1.0);
}`;

export const finish =
  fragment +
  `
uniform sampler2D nearGlow, farGlow;
uniform float bloom;
void main() {
  color = texture(source, uv);
  if (bloom > 0.0) {
    color.rgb += bloom * (texture(nearGlow, uv).rgb * 0.62 + texture(farGlow, uv).rgb * 0.38);
  }
  // Keep the dark palette and apply a soft shoulder only to highlights.
  vec3 over = max(vec3(0.0), color.rgb - 0.78);
  color.rgb = min(color.rgb, vec3(0.78)) + 0.22 * over / (over + 0.22);
}`;
