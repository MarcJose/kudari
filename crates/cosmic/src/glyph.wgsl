// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// The corners of kudari_core::quads: places in pixels of the interface, and images with the alpha
// multiplied in.

struct Frame {
    // What turns a place into one on the target: factors first, then what to add.
    place: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var nearest: sampler;

struct Point {
    @builtin(position) position: vec4<f32>,
    @location(0) sample: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) kind: vec4<f32>,
};

@vertex
fn corner(
    @location(0) place: vec2<f32>,
    @location(1) sample: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) kind: vec4<f32>,
) -> Point {
    return Point(vec4(place * frame.place.xy + frame.place.zw, 0.0, 1.0), sample, color, kind);
}

@fragment
fn pixel(point: Point) -> @location(0) vec4<f32> {
    let texel = textureSample(image, nearest, point.sample);
    // Colors of its own, as those of an emoji.
    if point.kind.x > 0.75 {
        return texel;
    }
    return point.color * texel.a;
}
