// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT
//
// The fills and glyphs of a frame on the graphics card: tools/shaders.py bakes this into
// glyph.frag.qsb.
#version 440

layout(location = 0) in vec2 sampleCoord;
layout(location = 1) in vec4 color;
layout(location = 2) in vec4 kind;

layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float textGamma;
};

layout(binding = 1) uniform sampler2D atlas;

void main()
{
    // The atlas holds glyphs white, or in their own colors, with their alpha multiplied in;
    // a fill takes a white pixel of it.
    vec4 texel = texture(atlas, sampleCoord);
    if (kind.x > 0.75) {
        fragColor = texel * qt_Opacity;
    } else if (kind.x < 0.25) {
        fragColor = color * texel.a;
    } else {
        // QPainter mixes such text with what lies behind it in linear light.
        vec3 text = color.rgb / max(color.a, 0.001);
        vec3 behind = kind.yzw;
        vec3 light = mix(pow(behind, vec3(textGamma)), pow(text, vec3(textGamma)), texel.a);
        vec3 mixed = pow(light, vec3(1.0 / textGamma));
        // The blending that follows adds (1 - alpha) of what is there, so over that color any
        // alpha gives the mixed one. This is how far the mixed color is on the way to that of
        // the text, so that a line or the edge of another glyph there stays what it is, too; but
        // enough that no channel has to take light away.
        float way = dot(abs(text - behind), vec3(1.0));
        float alpha = way > 0.0 ? dot(abs(mixed - behind), vec3(1.0)) / way : texel.a;
        vec3 least = (behind - mixed) / max(behind, vec3(0.001));
        alpha = clamp(max(alpha, max(least.r, max(least.g, least.b))), 0.0, 1.0);
        fragColor = vec4(max(mixed - behind * (1.0 - alpha), vec3(0.0)), alpha) * qt_Opacity;
    }
}
