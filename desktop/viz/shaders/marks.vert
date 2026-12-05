#version 440

// One unit quad, drawn once per mark instance.
layout(location = 0) in vec2 corner;

// Geometry buffer, rebuilt on data change only.
layout(location = 1) in vec4 position;   // xyz in mark space, w unused
layout(location = 2) in vec4 size;       // width, height, rotation (radians), stroke (px; 0 = filled)
layout(location = 3) in vec4 colour;     // straight RGBA
layout(location = 4) in vec2 shapeId;    // shape code, mark id (-1 = chrome, never dimmed)

// State buffer, rewritten on selection, filter and pulse changes.
layout(location = 5) in vec4 state;      // alpha scale, ring count, pulse start (s), unused

layout(std140, binding = 0) uniform Frame {
    mat4 transform;      // mark space -> item pixels (identity for 2D vizs)
    vec2 viewport;       // item size in logical px
    float yFlip;         // +1 when NDC y points up
    float time;          // seconds since the canvas clock started
    float hoveredId;     // -1 when nothing is hovered
    float globalAlpha;
    float pixelRatio;
    float pad;
};

layout(location = 0) out vec2 vLocal;
layout(location = 1) out vec4 vColour;
layout(location = 2) out vec4 vShape;    // shape, halfSize width, halfSize height, stroke
layout(location = 3) out vec3 vRing;     // ring count, pulse strength, margin
layout(location = 4) out float vParam;   // shape parameter (sector sweep in radians)

out gl_PerVertex { vec4 gl_Position; };

void main()
{
    vec4 projected = transform * vec4(position.xyz, 1.0);
    vec2 centre = projected.xy / max(projected.w, 1e-6);

    float rings = state.y;
    float pulse = state.z < 0.0 ? 0.0 : clamp(1.0 - (time - state.z) / 0.9, 0.0, 1.0);
    // Room outside the mark for rings (1px line, 2px gap, 3px step) and the pulse halo.
    float margin = 1.5 + rings * 3.0 + pulse * 6.0;
    vec2 halfSize = 0.5 * size.xy;
    vec2 expanded = halfSize + vec2(margin);

    bool interactive = shapeId.y >= 0.0;
    bool hovered = interactive && hoveredId >= 0.0 && abs(shapeId.y - hoveredId) < 0.5;
    bool dimmed = interactive && hoveredId >= 0.0 && !hovered;

    vec2 local = corner * expanded;
    float c = cos(size.z), s = sin(size.z);
    vec2 rotated = vec2(c * local.x - s * local.y, s * local.x + c * local.y);
    vec2 pixel = centre + rotated - vec2(0.0, hovered ? 1.0 : 0.0);

    vec2 ndc = pixel / viewport * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y * yFlip, 0.0, 1.0);

    float alpha = colour.a * state.x * globalAlpha;
    if (hovered)
        alpha = max(alpha, 1.0 * globalAlpha);
    if (dimmed)
        alpha *= 0.4;

    vLocal = local;
    vColour = vec4(colour.rgb, alpha);
    vShape = vec4(shapeId.x, halfSize, size.w);
    vRing = vec3(rings, pulse, margin);
    vParam = position.w;
}
