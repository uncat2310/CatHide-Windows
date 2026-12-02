/**
 * Render pipeline, all full-screen passes:
 *   scene  → A   image (pan/zoom) over the canvas colour
 *   blur   A → B → C → B → C   separable Gaussian at half resolution
 *   glass  A,C → D   SDF union of all panels: refraction, tint, rim light, shadow
 *   lens   D → screen   clear magnifying lenses on top (drag state of controls)
 * Coordinates in the passes are device pixels with y pointing down, like the DOM.
 */

export const VS = /* glsl */ `#version 300 es
void main(){ vec2 p = vec2(float((gl_VertexID<<1)&2), float(gl_VertexID&2)); gl_Position = vec4(p*2.0-1.0, 0.0, 1.0); }`;

const HEAD = /* glsl */ `#version 300 es
precision highp float;
out vec4 o;
uniform vec2 uRes;
vec2 P(){ return vec2(gl_FragCoord.x, uRes.y - gl_FragCoord.y); }
vec4 S4(sampler2D t, vec2 p){ return texture(t, vec2(p.x, uRes.y - p.y) / uRes); }
vec3 S(sampler2D t, vec2 p){ return S4(t, p).rgb; }
float sdRB(vec2 p, vec2 b, float r){ vec2 q = abs(p) - b + r; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r; }
`;

export const MAX_SHAPES = 12;
export const MAX_LENSES = 4;

// Image on the canvas mat, drawn like the Mac canvas: soft drop shadow (blur 18, 4px down,
// black 24%), 8px checkerboard under transparent pixels, and a hairline border.
export const FS_SCENE = HEAD + /* glsl */ `
uniform sampler2D uImg; uniform vec2 uVis, uTex, uPan; uniform vec4 uCrop; uniform float uZoom, uHasImg, uDpr, uDark, uBgA, uRot; uniform vec3 uBg;
// visible (rotated, cropped) pixel → unrotated texture uv
vec2 sourceUV(vec2 q){
  bool odd = mod(uRot, 2.0) > 0.5;
  vec2 rd = odd ? uTex.yx : uTex;
  vec2 r = q + uCrop.xy * rd;
  vec2 s = uRot < 0.5 ? r : uRot < 1.5 ? vec2(r.y, uTex.y - r.x) : uRot < 2.5 ? uTex - r : vec2(uTex.x - r.y, r.x);
  return s / uTex;
}
void main(){
  vec2 p = P();
  vec3 c = uBg;
  float a = uBgA; // background opacity: < 1 lets the Acrylic window backdrop through
  if (uHasImg > 0.5) {
    vec2 half_ = uVis * uZoom * 0.5;
    vec2 center = uPan + half_;
    float ds = max(sdRB(p - center - vec2(0.0, 4.0 * uDpr), half_, 0.0), 0.0);
    float sigma = 9.0 * uDpr;
    float shade = mix(0.24, 0.45, uDark) * exp(-ds * ds / (2.0 * sigma * sigma));
    c *= 1.0 - shade;
    a = mix(a, 1.0, shade * 2.0);
    float d = sdRB(p - center, half_, 0.0);
    if (d < 0.0) {
      a = 1.0;
      vec2 uv = sourceUV((p - uPan) / uZoom);
      vec2 q = floor((p - uPan) / (8.0 * uDpr));
      vec3 chk = mod(q.x + q.y, 2.0) < 0.5 ? vec3(0.86) : vec3(0.94);
      vec4 t = texture(uImg, uv);
      c = mix(chk, t.rgb, t.a);
      // Zoomed in, the image runs under the title bar: fade its top edge toward the canvas colour so
      // the app name and caption buttons (which have no glass) stay readable, like Photos does.
      c = mix(c, uBg, 0.7 * smoothstep(84.0 * uDpr, 0.0, p.y));
      if (-d < uDpr) c = mix(c, mix(vec3(0.0), vec3(1.0), uDark), mix(0.10, 0.12, uDark));
    }
  }
  o = vec4(c, a);
}`;

export const FS_BLUR = /* glsl */ `#version 300 es
precision highp float;
out vec4 o;
uniform sampler2D uSrc; uniform vec2 uOut, uStep;
void main(){
  vec2 uv = gl_FragCoord.xy / uOut;
  vec3 c = texture(uSrc, uv).rgb * 0.2270270;
  c += (texture(uSrc, uv + uStep * 1.3846154).rgb + texture(uSrc, uv - uStep * 1.3846154).rgb) * 0.3162162;
  c += (texture(uSrc, uv + uStep * 3.2307692).rgb + texture(uSrc, uv - uStep * 3.2307692).rgb) * 0.0702703;
  o = vec4(c, 1.0);
}`;

export const FS_GLASS = HEAD + /* glsl */ `
uniform sampler2D uSharp; uniform sampler2D uBlur;
uniform vec4 uRects[${MAX_SHAPES}]; uniform vec4 uRX[${MAX_SHAPES}]; uniform int uCount;
uniform float uK, uRefract, uBezel, uCA, uSpec, uTint, uDark, uDpr, uSat;
uniform vec3 uTintColor;
float smin(float a, float b, float k){ if (k <= 0.0) return min(a, b); float h = max(k - abs(a - b), 0.0) / k; return min(a, b) - h * h * k * 0.25; }
float map(vec2 p){ float d = 1e5; for (int i = 0; i < ${MAX_SHAPES}; i++){ if (i >= uCount) break; vec4 r = uRects[i]; d = smin(d, sdRB(p - r.xy, r.zw, uRX[i].x), uK); } return d; }
void main(){
  vec2 p = P();
  vec4 base = S4(uSharp, p);
  vec3 col = base.rgb;
  float alpha = base.a;
  float d = map(p);
  if (d > 48.0 * uDpr) { o = base; return; }
  // One pass over the panels for the per-panel drop shadow (strength uRX.z, spread scaled to the
  // panel's height so small buttons get a tight shadow) and the legibility frost (uRX.y).
  float sh = 0.0, fr = 0.0;
  for (int i = 0; i < ${MAX_SHAPES}; i++) {
    if (i >= uCount) break;
    vec4 r = uRects[i]; vec4 rx = uRX[i];
    fr = max(fr, rx.y * (1.0 - smoothstep(-10.0 * uDpr, 24.0 * uDpr, sdRB(p - r.xy, r.zw, rx.x))));
    if (rx.z <= 0.0) continue;
    float spread = clamp(r.w * 1.3, 8.0 * uDpr, 26.0 * uDpr);
    float di = sdRB(p - r.xy - vec2(0.0, spread * 0.27), r.zw, rx.x);
    sh = max(sh, rx.z * (1.0 - smoothstep(-6.0 * uDpr, spread, di)));
  }
  col *= 1.0 - sh * mix(0.13, 0.32, uDark);
  alpha = mix(alpha, 1.0, sh * 0.6);
  if (d < 1.5) {
    float e = 0.75;
    vec2 n = vec2(map(p + vec2(e, 0.0)) - map(p - vec2(e, 0.0)), map(p + vec2(0.0, e)) - map(p - vec2(0.0, e)));
    n /= max(length(n), 1e-4);
    float x = clamp(-d / max(uBezel * uDpr, 1.0), 0.0, 1.0);
    float prof = (1.0 - x) * (1.0 - x);
    vec2 off = -n * prof * uRefract * uDpr;
    // Clear glass, as on the Mac: the content behind stays sharp and is only bent at the rim. Panels
    // of text to read (frost ≥ 0.75: dialogs, settings, the OCR / translation panel) are frosted
    // instead, so a busy picture doesn't swim behind the words.
    float haze = smoothstep(0.6, 0.75, fr);
    vec3 g = vec3(S(uSharp, p + off * (1.0 + uCA)).r, S(uSharp, p + off).g, S(uSharp, p + off * (1.0 - uCA)).b);
    if (haze > 0.001) g = mix(g, vec3(S(uBlur, p + off * (1.0 + uCA)).r, S(uBlur, p + off).g, S(uBlur, p + off * (1.0 - uCA)).b), haze);
    float l = dot(g, vec3(0.299, 0.587, 0.114));
    g = clamp(mix(vec3(l), g, uSat), 0.0, 1.0);
    // A trace of white (charcoal in dark) so the glass reads as a surface; milky on frosted panels.
    float tint = clamp((uTint + fr * 0.12 + haze * 0.2) * mix(1.0, 1.4, uDark), 0.0, 0.6);
    // Legibility, like the system glass: where the backdrop is too dark for dark text (light
    // theme) or too bright for light text (dark theme), the glass veils it just enough to read.
    // Over suitable content nothing changes, so it stays clear wherever reading is already easy.
    if (fr > 0.001) {
      float tl = dot(uTintColor, vec3(0.299, 0.587, 0.114));
      float needLight = (0.6 - l) / max(tl - l, 1e-3);
      float needDark = (l - 0.38) / max(l - tl, 1e-3);
      tint = max(tint, clamp(mix(needLight, needDark, uDark), 0.0, 0.48 + 0.2 * min(fr, 0.8)));
    }
    g = mix(g, uTintColor, tint);
    // Light at the edge, as Apple's glass: a soft glow along the bend, and a hairline rim that is
    // clear only where it faces the light (top-left) and faintly on the far side; nearly nothing
    // elsewhere, so the outline never reads as a white border.
    g += mix(0.07, 0.035, uDark) * pow(1.0 - x, 4.0) * uSpec * 1.3;
    vec2 L = normalize(vec2(-0.5, -0.86));
    float ln = dot(n, L);
    float rim = 1.0 - smoothstep(0.0, 1.1 * uDpr, -d);
    g += rim * (0.02 + 0.5 * pow(max(ln, 0.0), 2.0) + 0.16 * pow(max(-ln, 0.0), 3.0)) * uSpec * mix(1.0, 0.55, uDark);
    g += pow(1.0 - x, 8.0) * max(ln, 0.0) * uSpec * 0.18;
    // Light glass: a faint shade inside the lower rim (the bend gathers the darker world below),
    // so the edge reads as a curved surface even over a white page.
    g *= 1.0 - (1.0 - uDark) * 0.06 * pow(1.0 - x, 5.0) * max(-ln, 0.0);
    float cover = clamp(0.5 - d, 0.0, 1.0);
    col = mix(col, g, cover);
    // …and a hairline just around it, the outline Apple's glass keeps on light backgrounds.
    col = mix(col, vec3(0.0), (1.0 - uDark) * 0.07 * clamp(1.4 - d / uDpr, 0.0, 1.0) * clamp(d / uDpr + 0.6, 0.0, 1.0));
    alpha = mix(alpha, 1.0, cover); // glass panels stay opaque
  }
  o = vec4(col, alpha);
}`;

export const FS_LENS = HEAD + /* glsl */ `
uniform sampler2D uSrc;
uniform vec4 uL[${MAX_LENSES}]; uniform vec4 uLP[${MAX_LENSES}]; uniform int uLN;
uniform float uDpr, uRefract, uCA, uSpec, uDark;
void main(){
  vec2 p = P();
  vec4 base = S4(uSrc, p);
  vec3 col = base.rgb;
  float alpha = base.a;
  if (uLN == 0) { o = base; return; }
  float d = 1e5; int bi = 0;
  for (int i = 0; i < ${MAX_LENSES}; i++){ if (i >= uLN) break; float di = sdRB(p - uL[i].xy, uL[i].zw, uLP[i].x); if (di < d){ d = di; bi = i; } }
  vec4 r = uL[bi]; vec4 lp = uLP[bi]; float amt = lp.y;
  float ds = sdRB(p - r.xy - vec2(0.0, 4.0 * uDpr), r.zw, lp.x);
  col *= 1.0 - (1.0 - smoothstep(-4.0 * uDpr, 16.0 * uDpr, ds)) * 0.22 * amt;
  if (d < 1.5) {
    float e = 0.75;
    vec2 q0 = p - r.xy;
    vec2 n = vec2(sdRB(q0 + vec2(e, 0.0), r.zw, lp.x) - sdRB(q0 - vec2(e, 0.0), r.zw, lp.x),
                  sdRB(q0 + vec2(0.0, e), r.zw, lp.x) - sdRB(q0 - vec2(0.0, e), r.zw, lp.x));
    n /= max(length(n), 1e-4);
    float bez = max(min(r.z, r.w) * 0.85, 1.0);
    float x = clamp(-d / bez, 0.0, 1.0);
    vec2 q = r.xy + q0 / lp.z;
    vec2 off = -n * (1.0 - x) * (1.0 - x) * min(uRefract * 1.3 * uDpr, bez * 1.2);
    float ca = uCA;
    vec3 g = vec3(S(uSrc, q + off * (1.0 + ca)).r, S(uSrc, q + off).g, S(uSrc, q + off * (1.0 - ca)).b);
    g = mix(g, mix(vec3(1.0), vec3(0.0), uDark), 0.04);
    vec2 L = normalize(vec2(-0.5, -0.86));
    float ln = dot(n, L);
    // Bright glass rim, strongest where it faces the light (top-left) and its opposite edge, as
    // on the Mac lens, plus a soft inner glow just inside it.
    float rim = 1.0 - smoothstep(0.0, 3.0 * uDpr, -d);
    g += rim * (0.22 + 0.9 * pow(max(ln, 0.0), 1.5) + 0.5 * pow(max(-ln, 0.0), 2.0)) * max(uSpec, 0.2);
    g += (1.0 - smoothstep(0.0, 9.0 * uDpr, -d)) * 0.07;
    g += pow(1.0 - x, 5.0) * 0.10 * uSpec;
    float cover = clamp(0.5 - d, 0.0, 1.0) * amt;
    col = mix(col, g, cover);
    alpha = mix(alpha, 1.0, cover);
  }
  o = vec4(col, alpha);
}`;
