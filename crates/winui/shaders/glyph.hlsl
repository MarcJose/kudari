// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT
//
// The fills and glyphs of a frame on the graphics card; build.rs compiles this.

cbuffer Frame : register(b0)
{
    // From pixels of the interface in the terminal to the target: factors and then offsets.
    float4 place;
    // What DirectWrite corrects the brightness of text with on this computer.
    float4 gamma;
    float4 contrast;
};

Texture2D atlas : register(t0);
SamplerState nearest : register(s0);

struct Corner
{
    float2 position : POSITION;
    float2 sample : TEXCOORD;
    // The color of a fill or glyph, with its alpha multiplied in.
    float4 color : COLOR;
    // What to do, as `SHAPED` and the others in the core, and the color behind a glyph.
    float4 kind : KIND;
};

struct Point
{
    float4 position : SV_Position;
    float2 sample : TEXCOORD;
    float4 color : COLOR;
    nointerpolation float4 kind : KIND;
};

Point corner(Corner input)
{
    Point output;
    output.position = float4(input.position * place.xy + place.zw, 0.0, 1.0);
    output.sample = input.sample;
    output.color = input.color;
    output.kind = input.kind;
    return output;
}

float4 pixel(Point input) : SV_Target
{
    // The atlas holds glyphs white, or in their own colors, with their alpha multiplied in; a
    // fill takes a white pixel of it.
    float4 texel = atlas.Sample(nearest, input.sample);
    if (input.kind.x > 0.75) {
        return texel;
    }
    // Windows makes text stronger or lighter by its brightness, in these two steps. An alpha of
    // 1, as that of a fill, stays what it is.
    float alpha = texel.a;
    float3 text = input.color.rgb / max(input.color.a, 0.001);
    float lightness = dot(text, float3(0.30, 0.59, 0.11));
    float more = contrast.x * saturate(4.0 * (0.75 - lightness));
    alpha = alpha * (more + 1.0) / (alpha * more + 1.0);
    float way = dot(text, float3(0.25, 0.5, 0.25));
    alpha += alpha * (1.0 - alpha) * ((gamma.x * way + gamma.y) * alpha + gamma.z * way + gamma.w);
    return input.color * saturate(alpha);
}
