/**
 * One full-screen pass: the image (pan/zoom) over the canvas colour, straight to the screen. The
 * glass over it is the DOM's (glisse), which bends this canvas through backdrop-filter.
 * Coordinates are device pixels with y pointing down, like the DOM.
 */

export const VS = /* glsl */ `#version 300 es
void main(){ vec2 p = vec2(float((gl_VertexID<<1)&2), float(gl_VertexID&2)); gl_Position = vec4(p*2.0-1.0, 0.0, 1.0); }`;

const HEAD = /* glsl */ `#version 300 es
precision highp float;
out vec4 o;
uniform vec2 uRes;
vec2 P(){ return vec2(gl_FragCoord.x, uRes.y - gl_FragCoord.y); }
float sdRB(vec2 p, vec2 b, float r){ vec2 q = abs(p) - b + r; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r; }
`;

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
