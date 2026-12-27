// A single triangle covers the render target. No window-system swap chain.
float4 vertex(uint i : SV_VertexID) : SV_Position {
    return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1);
}

Texture2D<float4> frame : register(t0);
SamplerState linearClamp : register(s0);
cbuffer Geometry : register(b0) {
    float2 content, texel;
    float2 origin, extent;
};

// Positions are pixel centres in the encoded image. Clamp before filtering:
// the unused part of a WGC allocation may contain an older, wider window.
float3 rgb(float2 position) {
    float2 p = position - origin;
    if (any(p < 0) || any(p >= extent)) return 0;
    float2 uv = clamp(p * (content / extent), 0.5, content - 0.5) * texel;
    return frame.SampleLevel(linearClamp, uv, 0).rgb;
}

// BT.709 limited range. The two views share one NV12 texture, but only one
// is bound per draw. Average all four pixel centres for one UV pair.
float luma(float4 pos : SV_Position) : SV_Target {
    return (16 + dot(rgb(pos.xy), float3(46.5594, 156.6288, 15.8118))) / 255;
}

float2 chroma(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy * 2;
    float3 c = (rgb(p + float2(-0.5,-0.5)) + rgb(p + float2(0.5,-0.5)) +
                rgb(p + float2(-0.5, 0.5)) + rgb(p + float2(0.5, 0.5))) * 0.25;
    return (128 + float2(dot(c, float3(-25.6642, -86.3358, 112)),
                         dot(c, float3(112, -101.7303, -10.2697)))) / 255;
}
