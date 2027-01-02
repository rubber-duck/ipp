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
// Several rays spread like the microfacets of the surface. Each reads the mip
// of the scene that is as wide as its cone, so few of them look smooth.
export const reflections =
  fragment +
  `
uniform sampler2D depthMap, receiver;
uniform mat4 clip, inverseClip;
const int RAYS = 10;
const int STEPS = 36;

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

// Sixteen offsets in a 4x4 block, which the combining filter averages again.
float ordered(ivec2 p) {
  ivec2 a = p & 1, b = (p >> 1) & 1;
  return (float(((a.x ^ a.y) * 2 + a.y) * 4 + (b.x ^ b.y) * 2 + b.y) + 0.5) / 16.0;
}

vec3 trace(vec3 p, vec3 ray, float z, float start, float spread, float unit, float high) {
  vec4 origin = clip * vec4(p, 1.0);
  vec4 delta = clip * vec4(ray * unit, 0.0);
  float previous = 0.0;
  for (int i = 0; i < STEPS; i++) {
    float k = (float(i) + start) / float(STEPS);
    float at = 1.0 + high * k * k;
    vec4 q = origin + delta * at;
    if (q.w <= 0.0) return vec3(0.0);
    vec3 screen = q.xyz / q.w * 0.5 + 0.5;
    if (any(lessThanEqual(screen, vec3(0.0))) || any(greaterThanEqual(screen, vec3(1.0)))) return vec3(0.0);
    float surface = textureLod(depthMap, screen.xy, 0.0).r;
    if (screen.z > surface) {
      // A surface is as thick as the last step was long, and a little more.
      vec3 front = unproject(screen.xy, surface), here = unproject(screen.xy, screen.z);
      if (length(here - front) < unit * (at - previous) * 1.6 + 0.3) {
        float lo = previous, hi = at;
        for (int j = 0; j < 4; j++) {
          float mid = (lo + hi) * 0.5;
          q = origin + delta * mid;
          vec3 s = q.xyz / q.w * 0.5 + 0.5;
          if (s.z > textureLod(depthMap, s.xy, 0.0).r) hi = mid;
          else lo = mid;
        }
        q = origin + delta * hi;
        screen = q.xyz / q.w * 0.5 + 0.5;
        vec2 edge = min(screen.xy, 1.0 - screen.xy);
        float fade = smoothstep(0.0, 0.06, edge.x) * smoothstep(0.0, 0.06, edge.y);
        fade *= 1.0 - smoothstep(0.5 * high, high, hi);
        float lod = log2(max(1.0, spread * hi));
        // One bright sample must not show as a dot.
        vec3 c = min(textureLod(source, screen.xy, lod).rgb, vec3(24.0));
        return c * fade;
      }
    }
    previous = at;
  }
  return vec3(0.0);
}

void main() {
  color = vec4(0.0);
  vec4 material = texture(receiver, uv);
  if (material.a < 0.002 || material.b > 0.97) return;
  float z = texture(depthMap, uv).r;
  vec3 p = unproject(uv, z);
  vec3 incident = normalize(unproject(uv, 0.75) - unproject(uv, 0.0));
  vec3 n = normalOf(material.xy);
  if (dot(n, incident) >= -0.015) return;
  vec2 size = vec2(textureSize(source, 0));
  float unit = length(unproject(uv + vec2(1.0 / size.x, 0.0), z) - p);
  float rough = material.b * material.b;
  vec3 side = normalize(cross(n, incident)), along = cross(side, n);
  float shift = ordered(ivec2(gl_FragCoord.xy));
  vec3 total = vec3(0.0);
  for (int i = 0; i < RAYS; i++) {
    // Stratified microfacets. The tail of their distribution is long.
    vec2 u = fract(vec2((float(i) + shift) / float(RAYS), float(i) * 0.618034 + shift * 0.7548777));
    float wide = rough * sqrt(u.x / max(0.06, 1.0 - u.x));
    float turn = 6.2831853 * u.y;
    vec3 h = normalize(n + wide * (cos(turn) * side * 0.45 + sin(turn) * along * 1.3));
    vec3 ray = reflect(incident, h);
    if (dot(ray, n) <= 0.01) ray = normalize(ray + n * (0.02 - 2.0 * min(0.0, dot(ray, n))));
    total += trace(p + n * unit, ray, z, fract(shift + float(i) * 0.381966), 0.02 + rough * 0.5, unit, 0.75 * size.y);
  }
  color = vec4(total / float(RAYS), 1.0);
}`;

export const combine =
  fragment +
  `
uniform sampler2D receiver, traced, planar, depthMap;
uniform float gain;
void main() {
  vec4 scene = texture(source, uv);
  color = vec4(scene.rgb, 1.0);
  vec4 surface = texture(receiver, uv);
  // Blended draws have left their coverage in the alpha of the scene.
  surface.a *= 1.0 - clamp(scene.a, 0.0, 1.0);
  if (surface.a <= 0.0) return;
  // The block that the rays were spread over, without other surfaces.
  vec2 size = vec2(textureSize(traced, 0));
  ivec2 corner = ivec2(floor(uv * size - 1.5)), last = ivec2(size) - 1;
  vec2 full = vec2(textureSize(receiver, 0)) / size;
  vec3 total = vec3(0.0);
  float sum = 0.0;
  for (int y = 0; y < 4; y++) for (int x = 0; x < 4; x++) {
    ivec2 at = clamp(corner + ivec2(x, y), ivec2(0), last);
    vec4 other = texelFetch(receiver, ivec2((vec2(at) + 0.5) * full), 0);
    vec3 off = abs(other.xyz - surface.xyz);
    float w = max(0.0005, 1.0 - 6.0 * max(off.x, max(off.y, off.z))) * step(0.001, other.a) + 0.00001;
    total += texelFetch(traced, at, 0).rgb * w;
    sum += w;
  }
  vec3 reflected = total / sum + texture(planar, uv).rgb * (1.0 - surface.b * surface.b);
  color.rgb += reflected * surface.a * gain;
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

// Halve an image without shimmer: one wide and one narrow box.
export const shrink =
  fragment +
  `
void main() {
  vec2 d = 1.0 / vec2(textureSize(source, 0));
  vec3 inner = texture(source, uv + d * vec2(-1.0, -1.0)).rgb + texture(source, uv + d * vec2(1.0, -1.0)).rgb
    + texture(source, uv + d * vec2(-1.0, 1.0)).rgb + texture(source, uv + d).rgb;
  vec3 middle = texture(source, uv).rgb;
  vec3 edges = texture(source, uv + d * vec2(-2.0, 0.0)).rgb + texture(source, uv + d * vec2(2.0, 0.0)).rgb
    + texture(source, uv + d * vec2(0.0, -2.0)).rgb + texture(source, uv + d * vec2(0.0, 2.0)).rgb;
  vec3 corners = texture(source, uv + d * vec2(-2.0, -2.0)).rgb + texture(source, uv + d * vec2(2.0, -2.0)).rgb
    + texture(source, uv + d * vec2(-2.0, 2.0)).rgb + texture(source, uv + d * 2.0).rgb;
  color = vec4(inner * 0.125 + middle * 0.125 + edges * 0.0625 + corners * 0.03125, 1.0);
}`;

// Add the wider halo below to the one of this size. Every size holds as much
// light as the one before, so a halo falls off like light does in haze.
export const spread =
  fragment +
  `
uniform sampler2D wider;
uniform float share;
void main() {
  vec2 d = 1.0 / vec2(textureSize(wider, 0));
  vec3 c = texture(wider, uv).rgb * 4.0;
  c += (texture(wider, uv + vec2(d.x, 0.0)).rgb + texture(wider, uv - vec2(d.x, 0.0)).rgb
    + texture(wider, uv + vec2(0.0, d.y)).rgb + texture(wider, uv - vec2(0.0, d.y)).rgb) * 2.0;
  c += texture(wider, uv + d).rgb + texture(wider, uv - d).rgb
    + texture(wider, uv + vec2(d.x, -d.y)).rgb + texture(wider, uv + vec2(-d.x, d.y)).rgb;
  color = vec4(texture(source, uv).rgb + c / 16.0 * share, 1.0);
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
uniform float bloom, neon;
float noise(vec2 p) {
  return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}
void main() {
  color = texture(source, uv);
  if (neon > 0.0) {
    vec3 c = color.rgb + bloom * texture(nearGlow, uv).rgb;
    // What is brighter than the screen leaks into all channels and turns white,
    // like an overexposed tube. Its color stays in the halo around it.
    float peak = max(c.r, max(c.g, c.b));
    c += max(0.0, peak - 0.8) * vec3(0.055, 0.05, 0.042);
    vec3 over = max(vec3(0.0), c - 0.7);
    c = min(c, vec3(0.7)) + 0.3 * over / (over + 0.55);
    // Wide soft light shows steps on a screen of 8 bits without this.
    c += (noise(gl_FragCoord.xy) - 0.5) * (0.0006 + 0.008 * sqrt(max(c, vec3(0.0))));
    color = vec4(max(c, vec3(0.0)), color.a);
    return;
  }
  if (bloom > 0.0) {
    color.rgb += bloom * (texture(nearGlow, uv).rgb * 0.62 + texture(farGlow, uv).rgb * 0.38);
  }
  // Keep the dark palette and apply a soft shoulder only to highlights.
  vec3 over = max(vec3(0.0), color.rgb - 0.78);
  color.rgb = min(color.rgb, vec3(0.78)) + 0.22 * over / (over + 0.22);
}`;
