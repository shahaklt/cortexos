#version 440

layout(location = 0) in vec2 vLocal;
layout(location = 1) in vec4 vColour;
layout(location = 2) in vec4 vShape;
layout(location = 3) in vec3 vRing;
layout(location = 4) in float vParam;

layout(location = 0) out vec4 fragColour;

layout(std140, binding = 0) uniform Frame {
    mat4 transform;
    vec2 viewport;
    float yFlip;
    float time;
    float hoveredId;
    float globalAlpha;
    float pixelRatio;
    float pad;
};

// Shape codes, mirrored in vizcanvas.h.
const int RECT = 0;
const int CIRCLE = 1;
const int RING = 2;
const int TRIANGLE = 3;
const int DIAMOND = 4;
const int CHEVRON = 5;
const int HEXAGON = 6;
const int CROSS = 7;
const int ASTERISK = 8;
const int SQUARE = 9;
const int SECTOR = 10;
const int TICK = 11;   // annulus of thickness `stroke`, sweep `vParam` centred on +x

float box(vec2 p, vec2 b)
{
    vec2 d = abs(p) - b;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

float segment(vec2 p, vec2 a, vec2 b)
{
    vec2 pa = p - a, ba = b - a;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

float triangle(vec2 p, float r)
{
    const float k = sqrt(3.0);
    p.y = -p.y;
    p.x = abs(p.x) - r;
    p.y = p.y + r / k;
    if (p.x + k * p.y > 0.0)
        p = vec2(p.x - k * p.y, -k * p.x - p.y) / 2.0;
    p.x -= clamp(p.x, -2.0 * r, 0.0);
    return -length(p) * sign(p.y);
}

float hexagon(vec2 p, float r)
{
    const vec3 k = vec3(-0.866025404, 0.5, 0.577350269);
    p = abs(p);
    p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
    p -= vec2(clamp(p.x, -k.z * r, k.z * r), r);
    return length(p) * sign(p.y);
}

// Signed distance in pixels; negative inside.
float shapeDistance(int shape, vec2 p, vec2 h, float stroke, float param)
{
    float r = min(h.x, h.y);
    float line = max(stroke, 1.0) * 0.5;
    if (shape == RECT)
        return box(p, h);
    if (shape == SQUARE)
        return box(p, vec2(r));
    if (shape == CIRCLE)
        return length(p) - r;
    if (shape == RING)
        return abs(length(p) - r + line) - line;
    if (shape == TRIANGLE)
        return triangle(p, r * 0.9);
    if (shape == DIAMOND)
        return (abs(p.x) + abs(p.y) - r) * 0.7071;
    if (shape == CHEVRON) {
        float a = segment(p, vec2(-r, -r * 0.45), vec2(0.0, r * 0.45));
        float b = segment(p, vec2(0.0, r * 0.45), vec2(r, -r * 0.45));
        return min(a, b) - line;
    }
    if (shape == SECTOR) {
        float radius = length(p);
        float band = abs(radius - (r - stroke * 0.5)) - stroke * 0.5;
        // Angular edge as an arc-length distance so AA stays even along the cut.
        float angle = abs(atan(p.y, p.x)) - param * 0.5;
        return max(band, angle * radius);
    }
    if (shape == TICK) {
        float a = segment(p, vec2(-r * 0.75, 0.0), vec2(-r * 0.2, r * 0.55));
        float b = segment(p, vec2(-r * 0.2, r * 0.55), vec2(r * 0.8, -r * 0.6));
        return min(a, b) - line;
    }
    if (shape == HEXAGON)
        return hexagon(p, r * 0.9);
    if (shape == CROSS)
        return min(segment(p, vec2(-r), vec2(r)), segment(p, vec2(-r, r), vec2(r, -r))) - line;
    if (shape == ASTERISK) {
        float d = segment(p, vec2(0.0, -r), vec2(0.0, r));
        d = min(d, segment(p, vec2(-r * 0.866, -r * 0.5), vec2(r * 0.866, r * 0.5)));
        d = min(d, segment(p, vec2(-r * 0.866, r * 0.5), vec2(r * 0.866, -r * 0.5)));
        return d - line;
    }
    return box(p, h);
}

void main()
{
    int shape = int(vShape.x + 0.5);
    vec2 h = vShape.yz;
    float stroke = vShape.w;
    float d = shapeDistance(shape, vLocal, h, stroke, vParam);
    bool lineGlyph = shape == TICK || shape == SECTOR || shape == RING || shape == CHEVRON || shape == CROSS || shape == ASTERISK;
    // A stroke on a filled shape draws its outline instead.
    if (stroke > 0.0 && !lineGlyph)
        d = abs(d + stroke * 0.5) - stroke * 0.5;
    float aa = 0.5 / max(pixelRatio, 1.0);
    float body = clamp(0.5 - d / (2.0 * aa), 0.0, 1.0);

    // Selection and review rings: white, 1px, 2px gap, 3px step between rings.
    float ring = 0.0;
    int rings = int(vRing.x + 0.5);
    for (int i = 0; i < rings; ++i) {
        float centre = 2.5 + float(i) * 3.0;
        ring = max(ring, clamp(0.5 - (abs(d - centre) - 0.5) / (2.0 * aa), 0.0, 1.0));
    }

    float halo = vRing.y > 0.0 ? vRing.y * clamp(1.0 - max(d, 0.0) / 6.0, 0.0, 1.0) * 0.6 : 0.0;

    vec3 rgb = vColour.rgb;
    float alpha = vColour.a * body;
    // Rings and halo sit outside the body, so composite them under it.
    float ringAlpha = ring * globalAlpha * (1.0 - body);
    float haloAlpha = halo * vColour.a * (1.0 - body) * (1.0 - ring);
    vec3 premultiplied = rgb * alpha + vec3(1.0) * ringAlpha + rgb * haloAlpha;
    float total = alpha + ringAlpha + haloAlpha;
    if (total <= 0.001)
        discard;
    fragColour = vec4(premultiplied, min(total, 1.0));
}
