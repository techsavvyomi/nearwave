// Draws the README intro animation, frame by frame.
//
// Script (12.6 s, loops):
//   0.0 - 3.7   "Apple shares only with Apple."  A whole apple drops in. A Mac and an
//               iPhone appear inside a walled garden and swap files at time-lapse speed.
//   3.7 - 5.8   "Your Android phone? Left outside."  A lock appears on the wall, an
//               Android phone slides in outside it, and every file it throws bounces off.
//   5.8 - 7.7   "Meet Nearwave."  The logo lands; its waves break the wall, and the
//               apple and the iPhone fade away.
//   7.7 - 10.6  "Now your Mac and Android share files."  The Mac and the phone move
//               together and files fly both ways, faster and faster.
//  10.6 - 12.6  End card: Nearwave, Quick Share between Mac and Android, free and open source.
//
// Make it:
//   swiftc -O assets/make-intro.swift -o /tmp/make-intro && /tmp/make-intro /tmp/intro-frames
//   ffmpeg -framerate 30 -i /tmp/intro-frames/f%04d.png -c:v libx264 -pix_fmt yuv420p \
//          -crf 20 -movflags +faststart docs/intro.mp4
//   ffmpeg -framerate 30 -i /tmp/intro-frames/f%04d.png -vf "fps=20,scale=960:-1:flags=lanczos,\
//          split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];\
//          [b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle" -loop 0 docs/intro.gif
import AppKit
import ImageIO
import UniformTypeIdentifiers

let W: CGFloat = 1920, H: CGFloat = 1080
let FPS = 30.0
let LENGTH = 12.6

var ctx: CGContext!

// MARK: - Colours

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255, alpha: a)
}
let TEXT: UInt32 = 0xEEF2FA, MUTED: UInt32 = 0x8C96AB, ACCENT: UInt32 = 0x5B8DFF
let GREEN: UInt32 = 0x3DDC84, RED: UInt32 = 0xFF5A5F, WALL: UInt32 = 0xC3CCDD
let FILE_COLORS: [UInt32] = [0xF2994A, 0x5B8DFF, 0xB57BFF, 0xFF5A5F]

// MARK: - Timing

/// 0 before `a`, 1 after `b`, linear between.
func prog(_ t: Double, _ a: Double, _ b: Double) -> CGFloat { CGFloat(min(max((t - a) / (b - a), 0), 1)) }
func easeOut(_ x: CGFloat) -> CGFloat { 1 - pow(1 - x, 3) }
func easeIn(_ x: CGFloat) -> CGFloat { x * x * x }
func easeInOut(_ x: CGFloat) -> CGFloat { x < 0.5 ? 4 * x * x * x : 1 - pow(-2 * x + 2, 3) / 2 }
func easeOutBack(_ x: CGFloat) -> CGFloat {
    let c1: CGFloat = 1.70158, c3 = c1 + 1
    return 1 + c3 * pow(x - 1, 3) + c1 * pow(x - 1, 2)
}
/// Fades in over `a ... a + fade` and out over `b - fade ... b`.
func shown(_ t: Double, _ a: Double, _ b: Double, fade: Double = 0.35) -> CGFloat {
    min(prog(t, a, a + fade), 1 - prog(t, b - fade, b))
}
func lerp(_ a: CGFloat, _ b: CGFloat, _ t: CGFloat) -> CGFloat { a + (b - a) * t }
func lerp(_ a: CGPoint, _ b: CGPoint, _ t: CGFloat) -> CGPoint { CGPoint(x: lerp(a.x, b.x, t), y: lerp(a.y, b.y, t)) }
func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
func quad(_ a: CGPoint, _ c: CGPoint, _ b: CGPoint, _ t: CGFloat) -> CGPoint {
    let u = 1 - t
    return pt(u * u * a.x + 2 * u * t * c.x + t * t * b.x, u * u * a.y + 2 * u * t * c.y + t * t * b.y)
}

// MARK: - Drawing helpers

func linear(_ path: CGPath, _ colors: [CGColor], _ a: CGPoint, _ b: CGPoint) {
    ctx.saveGState()
    ctx.addPath(path)
    ctx.clip()
    let g = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: colors as CFArray, locations: nil)!
    ctx.drawLinearGradient(g, start: a, end: b, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    ctx.restoreGState()
}

func layer(_ alpha: CGFloat, _ draw: () -> Void) {
    guard alpha > 0.002 else { return }
    ctx.saveGState()
    ctx.setAlpha(min(alpha, 1))
    ctx.beginTransparencyLayer(auxiliaryInfo: nil)
    draw()
    ctx.endTransparencyLayer()
    ctx.restoreGState()
}

func circle(_ c: CGPoint, _ r: CGFloat) -> CGRect { CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2) }

func ring(_ c: CGPoint, _ radius: CGFloat, width: CGFloat, color: CGColor) {
    ctx.setStrokeColor(color)
    ctx.setLineWidth(width)
    ctx.strokeEllipse(in: circle(c, radius))
}

func drawText(_ s: String, _ c: CGPoint, _ size: CGFloat, _ weight: NSFont.Weight, _ color: UInt32,
              alpha: CGFloat = 1, kern: CGFloat = 0) {
    guard alpha > 0.002 else { return }
    let attrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: size, weight: weight),
        .foregroundColor: NSColor(cgColor: rgb(color, min(alpha, 1)))!,
        .kern: kern,
    ]
    let str = NSAttributedString(string: s, attributes: attrs)
    let sz = str.size()
    str.draw(at: pt(c.x - sz.width / 2, c.y - sz.height / 2))
}

func textWidth(_ s: String, _ size: CGFloat, _ weight: NSFont.Weight) -> CGFloat {
    NSAttributedString(string: s, attributes: [.font: NSFont.systemFont(ofSize: size, weight: weight)]).size().width
}

// MARK: - Things

/// A whole apple: round, stem and leaf, no bite.
func drawApple(_ c: CGPoint, _ r: CGFloat, alpha: CGFloat = 1) {
    guard r > 0.5 else { return }
    layer(alpha) {
        ctx.setLineCap(.round)
        ctx.setStrokeColor(rgb(0x7A4A2A))
        ctx.setLineWidth(r * 0.10)
        ctx.move(to: pt(c.x, c.y - r * 0.5))
        ctx.addQuadCurve(to: pt(c.x + r * 0.10, c.y - r * 1.02), control: pt(c.x - r * 0.03, c.y - r * 0.85))
        ctx.strokePath()

        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { pt(c.x + x * r, c.y + y * r) }
        let body = CGMutablePath()
        body.move(to: p(0, -0.62))
        body.addCurve(to: p(1.0, -0.18), control1: p(0.28, -0.88), control2: p(0.98, -0.86))
        body.addCurve(to: p(0.42, 0.98), control1: p(1.03, 0.38), control2: p(0.76, 0.96))
        body.addCurve(to: p(0, 0.90), control1: p(0.24, 1.0), control2: p(0.13, 0.90))
        body.addCurve(to: p(-0.42, 0.98), control1: p(-0.13, 0.90), control2: p(-0.24, 1.0))
        body.addCurve(to: p(-1.0, -0.18), control1: p(-0.76, 0.96), control2: p(-1.03, 0.38))
        body.addCurve(to: p(0, -0.62), control1: p(-0.98, -0.86), control2: p(-0.28, -0.88))
        body.closeSubpath()
        ctx.saveGState()
        ctx.addPath(body)
        ctx.clip()
        let g = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                           colors: [rgb(0xFF8A7A), rgb(0xE5383B), rgb(0x9E1B27)] as CFArray,
                           locations: [0, 0.55, 1])!
        ctx.drawRadialGradient(g, startCenter: p(-0.35, -0.35), startRadius: 0, endCenter: p(-0.1, -0.1),
                               endRadius: r * 1.35, options: [.drawsAfterEndLocation])
        ctx.setFillColor(CGColor(gray: 1, alpha: 0.22))
        ctx.fillEllipse(in: CGRect(x: c.x - r * 0.68, y: c.y - r * 0.52, width: r * 0.26, height: r * 0.44))
        ctx.restoreGState()

        let leaf = CGMutablePath()
        leaf.move(to: p(0.10, -0.80))
        leaf.addCurve(to: p(0.72, -1.06), control1: p(0.22, -1.12), control2: p(0.55, -1.18))
        leaf.addCurve(to: p(0.10, -0.80), control1: p(0.58, -0.80), control2: p(0.30, -0.72))
        leaf.closeSubpath()
        linear(leaf, [rgb(0x86E09A), rgb(0x2E9E4F)], p(0.1, -1.1), p(0.6, -0.8))
    }
}

/// The Nearwave app icon: a blue squircle with a dot and three waves.
func drawLogo(_ c: CGPoint, _ size: CGFloat, alpha: CGFloat = 1, glow: CGFloat = 0) {
    guard size > 1 else { return }
    layer(alpha) {
        let rect = CGRect(x: c.x - size / 2, y: c.y - size / 2, width: size, height: size)
        let path = CGPath(roundedRect: rect, cornerWidth: size * 0.225, cornerHeight: size * 0.225, transform: nil)
        if glow > 0 {
            ctx.saveGState()
            ctx.setShadow(offset: .zero, blur: size * 0.45 * glow, color: rgb(ACCENT, 0.8))
            ctx.addPath(path)
            ctx.setFillColor(rgb(0x3A6FF5))
            ctx.fillPath()
            ctx.restoreGState()
        }
        linear(path, [rgb(0x6BA0FF), rgb(0x235CF0)], pt(rect.minX, rect.minY), pt(rect.maxX, rect.maxY))
        let origin = pt(rect.minX + size * 0.30, rect.midY)
        ctx.setLineCap(.round)
        for (i, r) in [0.20, 0.36, 0.52].enumerated() {
            ctx.setStrokeColor(CGColor(gray: 1, alpha: 1 - CGFloat(i) * 0.22))
            ctx.setLineWidth(size * 0.062)
            ctx.addArc(center: origin, radius: size * CGFloat(r), startAngle: -0.85, endAngle: 0.85, clockwise: false)
            ctx.strokePath()
        }
        ctx.setFillColor(CGColor(gray: 1, alpha: 1))
        ctx.fillEllipse(in: circle(origin, size * 0.075))
    }
}

func drawLaptop(_ c: CGPoint, _ w: CGFloat, alpha: CGFloat, content: (CGRect) -> Void) {
    layer(alpha) {
        let h = w * 0.64
        let lid = CGRect(x: c.x - w / 2, y: c.y - h / 2, width: w, height: h)
        let lidPath = CGPath(roundedRect: lid, cornerWidth: w * 0.045, cornerHeight: w * 0.045, transform: nil)
        linear(lidPath, [rgb(0x3A4458), rgb(0x232B3B)], pt(lid.minX, lid.minY), pt(lid.minX, lid.maxY))
        let screen = lid.insetBy(dx: w * 0.035, dy: w * 0.035)
        let screenPath = CGPath(roundedRect: screen, cornerWidth: w * 0.02, cornerHeight: w * 0.02, transform: nil)
        linear(screenPath, [rgb(0x18223D), rgb(0x0C1222)], pt(screen.minX, screen.minY), pt(screen.maxX, screen.maxY))
        ctx.saveGState()
        ctx.addPath(screenPath)
        ctx.clip()
        content(screen)
        ctx.restoreGState()
        let base = CGRect(x: c.x - w * 0.6, y: lid.maxY - 1, width: w * 1.2, height: w * 0.05)
        let basePath = CGPath(roundedRect: base, cornerWidth: w * 0.025, cornerHeight: w * 0.025, transform: nil)
        linear(basePath, [rgb(0xB4BCCB), rgb(0x6C7587)], pt(base.minX, base.minY), pt(base.minX, base.maxY))
        let notch = CGRect(x: c.x - w * 0.08, y: base.minY, width: w * 0.16, height: w * 0.014)
        ctx.setFillColor(rgb(0x5A6273))
        ctx.addPath(CGPath(roundedRect: notch, cornerWidth: w * 0.007, cornerHeight: w * 0.007, transform: nil))
        ctx.fillPath()
    }
}

func drawPhone(_ c: CGPoint, _ h: CGFloat, android: Bool, alpha: CGFloat, content: (CGRect) -> Void) {
    layer(alpha) {
        let w = h * 0.49
        let body = CGRect(x: c.x - w / 2, y: c.y - h / 2, width: w, height: h)
        let bodyPath = CGPath(roundedRect: body, cornerWidth: w * 0.2, cornerHeight: w * 0.2, transform: nil)
        let frame = android ? [rgb(0x5BE8A0), rgb(0x1F9E5A)] : [rgb(0xE2E6EE), rgb(0x8E96A6)]
        linear(bodyPath, frame, pt(body.minX, body.minY), pt(body.maxX, body.maxY))
        let screen = body.insetBy(dx: w * 0.055, dy: w * 0.055)
        let screenPath = CGPath(roundedRect: screen, cornerWidth: w * 0.15, cornerHeight: w * 0.15, transform: nil)
        linear(screenPath, [rgb(0x18223D), rgb(0x0C1222)], pt(screen.minX, screen.minY), pt(screen.maxX, screen.maxY))
        ctx.saveGState()
        ctx.addPath(screenPath)
        ctx.clip()
        content(screen)
        ctx.restoreGState()
        ctx.setFillColor(rgb(0x05070B))
        if android {
            ctx.fillEllipse(in: circle(pt(c.x, screen.minY + w * 0.09), w * 0.035))
        } else {
            let pill = CGRect(x: c.x - w * 0.15, y: screen.minY + w * 0.05, width: w * 0.3, height: w * 0.08)
            ctx.addPath(CGPath(roundedRect: pill, cornerWidth: w * 0.04, cornerHeight: w * 0.04, transform: nil))
            ctx.fillPath()
        }
    }
}

/// A home screen of app tiles, for the Android phone.
func appGrid(_ r: CGRect) {
    let colors: [UInt32] = [0x5B8DFF, 0x3DDC84, 0xF2994A, 0xB57BFF, 0xFF5A5F, 0x2BC4C4]
    let cell = r.width * 0.2, gap = r.width * 0.1
    let left = r.midX - (cell * 3 + gap * 2) / 2
    for row in 0..<4 {
        for col in 0..<3 {
            let x = left + CGFloat(col) * (cell + gap)
            let y = r.minY + r.height * 0.18 + CGFloat(row) * (cell + gap)
            let tile = CGRect(x: x, y: y, width: cell, height: cell)
            ctx.setFillColor(rgb(colors[(row * 3 + col) % colors.count], 0.85))
            ctx.addPath(CGPath(roundedRect: tile, cornerWidth: cell * 0.28, cornerHeight: cell * 0.28, transform: nil))
            ctx.fillPath()
        }
    }
}

/// A file on the move: photo, document, video or PDF.
func drawFile(_ c: CGPoint, _ s: CGFloat, kind: Int, alpha: CGFloat) {
    guard alpha > 0.002, s > 1 else { return }
    let rect = CGRect(x: c.x - s / 2, y: c.y - s / 2, width: s, height: s)
    ctx.setFillColor(rgb(FILE_COLORS[kind % 4], alpha))
    ctx.addPath(CGPath(roundedRect: rect, cornerWidth: s * 0.24, cornerHeight: s * 0.24, transform: nil))
    ctx.fillPath()
    let white = CGColor(gray: 1, alpha: alpha * 0.95)
    func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { pt(c.x + x * s, c.y + y * s) }
    switch kind % 4 {
    case 0: // photo
        ctx.setFillColor(white)
        ctx.fillEllipse(in: circle(p(0.15, -0.15), s * 0.08))
        ctx.move(to: p(-0.30, 0.24))
        ctx.addLine(to: p(-0.08, -0.06))
        ctx.addLine(to: p(0.06, 0.10))
        ctx.addLine(to: p(0.14, 0.02))
        ctx.addLine(to: p(0.30, 0.24))
        ctx.closePath()
        ctx.fillPath()
    case 1: // document
        ctx.setStrokeColor(white)
        ctx.setLineWidth(s * 0.07)
        ctx.setLineCap(.round)
        for (y, end) in [(-0.15, 0.2), (0.0, 0.2), (0.15, 0.06)] as [(CGFloat, CGFloat)] {
            ctx.move(to: p(-0.2, y))
            ctx.addLine(to: p(end, y))
        }
        ctx.strokePath()
    case 2: // video
        ctx.setFillColor(white)
        ctx.move(to: p(-0.10, -0.18))
        ctx.addLine(to: p(0.20, 0))
        ctx.addLine(to: p(-0.10, 0.18))
        ctx.closePath()
        ctx.fillPath()
    default:
        drawText("PDF", c, s * 0.27, .heavy, 0xFFFFFF, alpha: alpha)
    }
}

struct Flight {
    let start: Double
    let from: CGPoint
    let to: CGPoint
    let lift: CGFloat
    let kind: Int
}

/// Files going back and forth between `a` and `b`, one every `every` seconds.
func stream(_ start: Double, _ end: Double, every: Double, _ a: CGPoint, _ b: CGPoint, lifts: (CGFloat, CGFloat)) -> [Flight] {
    var out = [Flight]()
    var k = 0
    var s = start
    while s < end {
        let forward = [true, false, true, true, false, false, true, false][k % 8]
        out.append(Flight(start: s, from: forward ? a : b, to: forward ? b : a,
                          lift: forward ? lifts.0 : lifts.1, kind: (k * 3 + 1) % 4))
        k += 1
        s += every
    }
    return out
}

func drawFlight(_ f: Flight, _ t: Double, duration: Double, size: CGFloat, alpha: CGFloat, pulse: UInt32) {
    let u = CGFloat((t - f.start) / duration)
    let ctrl = pt((f.from.x + f.to.x) / 2, min(f.from.y, f.to.y) - f.lift)
    func scale(_ u: CGFloat) -> CGFloat { 0.45 + 0.55 * sin(.pi * u) }
    func edge(_ u: CGFloat) -> CGFloat { max(0, min(1, u / 0.12, (1 - u) / 0.12)) }
    if u >= 0 && u <= 1 {
        for k in (1...6).reversed() {
            let uu = u - CGFloat(k) * 0.03
            guard uu > 0 else { continue }
            drawFile(quad(f.from, ctrl, f.to, easeInOut(uu)), size * scale(uu), kind: f.kind,
                     alpha: alpha * edge(uu) * 0.08 * CGFloat(7 - k))
        }
        drawFile(quad(f.from, ctrl, f.to, easeInOut(u)), size * scale(u), kind: f.kind, alpha: alpha * edge(u))
    }
    let after = (t - f.start - duration) / 0.4
    if after >= 0 && after <= 1 {
        let q = CGFloat(after)
        ring(f.to, 30 + easeOut(q) * 70, width: 4, color: rgb(pulse, 0.5 * (1 - q) * alpha))
    }
}

func drawLock(_ c: CGPoint, _ s: CGFloat, alpha: CGFloat) {
    layer(alpha) {
        ctx.setFillColor(rgb(0x161E2E))
        ctx.fillEllipse(in: circle(c, s * 0.95))
        ring(c, s * 0.95, width: 3, color: rgb(WALL, 0.6))
        ctx.setStrokeColor(rgb(WALL))
        ctx.setLineWidth(s * 0.11)
        ctx.setLineCap(.round)
        ctx.move(to: pt(c.x - s * 0.24, c.y - s * 0.02))
        ctx.addLine(to: pt(c.x - s * 0.24, c.y - s * 0.18))
        ctx.addArc(center: pt(c.x, c.y - s * 0.18), radius: s * 0.24, startAngle: .pi, endAngle: 2 * .pi, clockwise: false)
        ctx.addLine(to: pt(c.x + s * 0.24, c.y - s * 0.02))
        ctx.strokePath()
        let body = CGRect(x: c.x - s * 0.38, y: c.y - s * 0.06, width: s * 0.76, height: s * 0.56)
        ctx.setFillColor(rgb(WALL))
        ctx.addPath(CGPath(roundedRect: body, cornerWidth: s * 0.12, cornerHeight: s * 0.12, transform: nil))
        ctx.fillPath()
        ctx.setFillColor(rgb(0x161E2E))
        ctx.fillEllipse(in: circle(pt(c.x, c.y + s * 0.18), s * 0.07))
    }
}

func caption(_ main: String, _ sub: String?, _ alpha: CGFloat) {
    guard alpha > 0.002 else { return }
    let rise = 14 * (1 - easeOut(alpha))
    let y: CGFloat = sub == nil ? 965 : 945
    drawText(main, pt(W / 2, y + rise), 56, .semibold, TEXT, alpha: alpha, kern: -0.5)
    if let sub {
        drawText(sub, pt(W / 2, y + 62 + rise), 32, .regular, MUTED, alpha: alpha)
    }
}

// MARK: - The film

let wallRect = CGRect(x: 170, y: 150, width: 1160, height: 710)
let gardenApple = pt(750, 330)
let macA = pt(430, 600), phoneA = pt(1070, 600), androidA = pt(1640, 600)
let macB = pt(540, 640), androidB = pt(1380, 640)
let impact = pt(1336, 545)
let streamA = stream(1.9, 5.5, every: 0.22, macA, phoneA, lifts: (190, 70))
let streamB = stream(7.8, 10.4, every: 0.15, macB, androidB, lifts: (200, 70))
let throwsAt = [4.4, 4.95, 5.4]

struct Star { let x: CGFloat; let y: CGFloat; let speed: CGFloat; let size: CGFloat; let alpha: CGFloat }
var seed: UInt64 = 7
func rnd() -> CGFloat {
    seed = seed &* 6364136223846793005 &+ 1442695040888963407
    return CGFloat(seed >> 33) / CGFloat(UInt64(1) << 31)
}
let stars = (0..<60).map { _ in
    Star(x: rnd() * W, y: rnd() * H, speed: 30 + rnd() * 110, size: 1.5 + rnd() * 2, alpha: 0.06 + rnd() * 0.14)
}

/// How fast time runs: faster while Mac and Android share.
func pace(_ t: Double) -> CGFloat { 1 + 4 * prog(t, 7.6, 8.2) - 4 * prog(t, 10.4, 10.9) }

func frame(_ t: Double, travel: CGFloat) {
    // Background, with drifting specks that streak when time speeds up.
    let bg = CGPath(rect: CGRect(x: 0, y: 0, width: W, height: H), transform: nil)
    linear(bg, [rgb(0x10172A), rgb(0x070A12)], pt(0, 0), pt(0, H))
    let glow = 0.06 + 0.08 * prog(t, 5.8, 6.4)
    let g = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                       colors: [rgb(ACCENT, glow), rgb(ACCENT, 0)] as CFArray, locations: [0, 1])!
    ctx.drawRadialGradient(g, startCenter: pt(960, 470), startRadius: 0, endCenter: pt(960, 470), endRadius: 900, options: [])
    ctx.setLineCap(.round)
    for s in stars {
        var x = (s.x - travel * s.speed).truncatingRemainder(dividingBy: W + 200)
        if x < -100 { x += W + 200 }
        let streak = 2 + s.speed * (pace(t) - 1) * 0.12
        ctx.setStrokeColor(CGColor(gray: 1, alpha: s.alpha))
        ctx.setLineWidth(s.size)
        ctx.move(to: pt(x, s.y))
        ctx.addLine(to: pt(x + streak, s.y))
        ctx.strokePath()
    }

    // Who is on stage.
    let dimmed = 1 - 0.5 * prog(t, 5.8, 6.2) + 0.5 * prog(t, 6.6, 7.2)
    let gone = prog(t, 6.1, 6.7)
    let garden = (1 - 0.5 * prog(t, 5.8, 6.2)) * (1 - gone)
    let ending = 1 - prog(t, 10.5, 10.9)
    let fadeAll = 1 - prog(t, 12.3, 12.6)
    let together = easeInOut(prog(t, 6.8, 7.6))

    // The wall around the Apple garden: drawn, locked, then broken by Nearwave's waves.
    let drawn = easeInOut(prog(t, 1.0, 1.8))
    let broken = prog(t, 6.1, 6.7)
    if drawn > 0 && broken < 1 {
        let s = 1 + 0.12 * easeOut(broken)
        let r = CGRect(x: wallRect.midX - wallRect.width * s / 2, y: wallRect.midY - wallRect.height * s / 2,
                       width: wallRect.width * s, height: wallRect.height * s)
        let path = CGPath(roundedRect: r, cornerWidth: 70 * s, cornerHeight: 70 * s, transform: nil)
        let a = (1 - 0.5 * prog(t, 5.8, 6.2)) * (1 - broken)
        ctx.setFillColor(rgb(0x1A2335, 0.35 * a * drawn))
        ctx.addPath(path)
        ctx.fillPath()
        ctx.saveGState()
        if broken > 0 {
            ctx.setLineDash(phase: 0, lengths: [60, 8 + 140 * easeOut(broken)])
        } else if drawn < 1 {
            let perimeter = 2 * (r.width + r.height)
            ctx.setLineDash(phase: 0, lengths: [perimeter * drawn, perimeter * 2])
        }
        ctx.setShadow(offset: .zero, blur: 24, color: rgb(WALL, 0.3 * a))
        ctx.addPath(path)
        ctx.setLineWidth(8)
        ctx.setLineCap(.round)
        ctx.setStrokeColor(rgb(WALL, 0.55 * a))
        ctx.strokePath()
        ctx.restoreGState()
    }

    // Nearwave's waves.
    for s in [5.95, 6.15, 6.35, 6.55] {
        let q = prog(t, s, s + 1.1)
        if q > 0 && q < 1 {
            ring(pt(960, 470), 120 + easeOut(q) * 950, width: 1 + 6 * (1 - q), color: rgb(ACCENT, 0.55 * (1 - q)))
        }
    }

    // The apple: drops in big, then settles above the Apple devices.
    let pop = easeOutBack(prog(t, 0.15, 0.85))
    let settle = easeInOut(prog(t, 1.0, 1.6))
    var appleC = lerp(pt(960, 450), gardenApple, settle)
    appleC.y -= 60 * easeIn(gone)
    drawApple(appleC, lerp(170, 100, settle) * pop, alpha: garden * prog(t, 0.15, 0.3))

    // The lock on the wall.
    let lockPop = easeOutBack(prog(t, 3.5, 3.85))
    drawLock(pt(wallRect.maxX, 380), 46 * lockPop, alpha: garden * prog(t, 3.5, 3.6))

    // Mac, iPhone and Android.
    let macPop = easeOutBack(prog(t, 1.2, 1.6))
    let macC = lerp(macA, macB, together)
    let macAlpha = prog(t, 1.2, 1.35) * dimmed * ending
    let showLogo = prog(t, 6.6, 7.2)
    drawLaptop(macC, 340 * max(macPop, 0.01), alpha: macAlpha) { r in
        drawApple(pt(r.midX, r.midY + 6), min(r.width, r.height) * 0.2 * macPop, alpha: 1 - showLogo)
        drawLogo(pt(r.midX, r.midY), r.height * 0.42, alpha: showLogo)
    }
    drawText("Mac", pt(macC.x, macC.y + 170), 34, .medium, MUTED, alpha: macAlpha * prog(t, 1.4, 1.7))

    let phonePop = easeOutBack(prog(t, 1.35, 1.75))
    let phoneAlpha = prog(t, 1.35, 1.5) * garden
    drawPhone(phoneA, 250 * max(phonePop, 0.01), android: false, alpha: phoneAlpha) { r in
        drawApple(pt(r.midX, r.midY + 4), r.width * 0.26 * phonePop)
    }
    drawText("iPhone", pt(phoneA.x, phoneA.y + 170), 34, .medium, MUTED, alpha: phoneAlpha * prog(t, 1.55, 1.85))

    let slide = easeOut(prog(t, 3.6, 4.2))
    var androidC = lerp(pt(2150, androidA.y), androidA, slide)
    androidC = lerp(androidC, androidB, together)
    let androidAlpha = prog(t, 3.6, 3.7) * dimmed * ending
    drawPhone(androidC, 250, android: true, alpha: androidAlpha, content: appGrid)
    drawText("Android", pt(androidC.x, androidC.y + 170), 34, .medium, MUTED, alpha: androidAlpha * prog(t, 3.9, 4.2))

    // Apple to Apple: files fly freely inside the wall.
    for f in streamA {
        drawFlight(f, t, duration: 0.75, size: 64, alpha: garden, pulse: ACCENT)
    }

    // Android to Mac: every file bounces off the wall.
    for (i, s) in throwsAt.enumerated() {
        let kind = [0, 3, 2][i]
        let a = 1 - 0.5 * prog(t, 5.8, 6.2)
        if t >= s && t < s + 0.3 {
            let u = CGFloat((t - s) / 0.3)
            let ctrl = pt((androidA.x + impact.x) / 2, impact.y - 90)
            for k in (1...4).reversed() {
                let uu = u - CGFloat(k) * 0.08
                if uu > 0 { drawFile(quad(androidA, ctrl, impact, uu * uu), 60, kind: kind, alpha: a * 0.1 * CGFloat(5 - k)) }
            }
            drawFile(quad(androidA, ctrl, impact, u * u), 60, kind: kind, alpha: a * min(1, u * 6))
        } else if t >= s + 0.3 && t < s + 0.85 {
            let u = CGFloat((t - s - 0.3) / 0.55)
            let pos = quad(impact, pt(1440, 460), pt(1540, 880), easeOut(u))
            drawFile(pos, 60 * (1 - 0.35 * u), kind: kind, alpha: a * (1 - u))
        }
        let q = CGFloat((t - s - 0.3) / 0.45)
        if q >= 0 && q <= 1 {
            ctx.saveGState()
            ctx.setShadow(offset: .zero, blur: 30, color: rgb(RED, 0.9 * (1 - q) * a))
            ctx.setStrokeColor(rgb(RED, 0.85 * (1 - q) * a))
            ctx.setLineWidth(10)
            ctx.setLineCap(.round)
            ctx.move(to: pt(wallRect.maxX, impact.y - 80))
            ctx.addLine(to: pt(wallRect.maxX, impact.y + 80))
            ctx.strokePath()
            ctx.restoreGState()
            ring(impact, 20 + easeOut(q) * 70, width: 4, color: rgb(RED, 0.6 * (1 - q) * a))
            let x = 20 * easeOutBack(min(1, q * 3))
            ctx.setStrokeColor(rgb(RED, (1 - q * q) * a))
            ctx.setLineWidth(9)
            ctx.move(to: pt(impact.x + 46 - x, impact.y - 70 - x))
            ctx.addLine(to: pt(impact.x + 46 + x, impact.y - 70 + x))
            ctx.move(to: pt(impact.x + 46 + x, impact.y - 70 - x))
            ctx.addLine(to: pt(impact.x + 46 - x, impact.y - 70 + x))
            ctx.strokePath()
        }
    }

    // Mac and Android: a wave between them and files both ways.
    let bridge = prog(t, 7.5, 7.9) * ending
    if bridge > 0 {
        ctx.saveGState()
        ctx.setLineDash(phase: CGFloat(-t * 140), lengths: [2, 26])
        ctx.setLineCap(.round)
        ctx.setLineWidth(7)
        ctx.setStrokeColor(rgb(ACCENT, 0.45 * bridge))
        ctx.move(to: pt(macB.x, macB.y - 130))
        ctx.addQuadCurve(to: pt(androidB.x, androidB.y - 140), control: pt(960, 330))
        ctx.strokePath()
        ctx.restoreGState()
    }
    for f in streamB {
        drawFlight(f, t, duration: 0.7, size: 64, alpha: ending, pulse: GREEN)
    }

    // The logo: lands, rises above Mac and Android, then takes the end card.
    let land = easeOutBack(prog(t, 5.8, 6.3))
    let rise = easeInOut(prog(t, 6.9, 7.6))
    let center = easeInOut(prog(t, 10.6, 11.1))
    let logoC = lerp(lerp(pt(960, 470), pt(960, 250), rise), pt(960, 360), center)
    let logoS = lerp(lerp(220, 150, rise), 210, center) * land
    let logoAlpha = prog(t, 5.8, 5.95) * fadeAll
    var beat = 7.6
    while beat < 12.3 {
        let q = prog(t, beat, beat + 1.2)
        if q > 0 && q < 1 {
            ring(logoC, logoS * (0.6 + easeOut(q)), width: 3, color: rgb(ACCENT, 0.35 * (1 - q) * logoAlpha))
        }
        beat += 0.9
    }
    drawLogo(logoC, logoS, alpha: logoAlpha, glow: 0.4 + 0.6 * (1 - prog(t, 6.2, 7.0)))

    // Words.
    caption("Apple shares only with Apple.", nil, shown(t, 1.5, 3.75))
    caption("Your Android phone? Left outside.", nil, shown(t, 3.95, 5.85))
    caption("Meet Nearwave.", nil, shown(t, 6.2, 7.7))
    caption("Now your Mac and Android share files.", "Quick Share, with nothing to install on the phone.",
            shown(t, 7.9, 10.55))

    // End card.
    let e1 = easeOut(prog(t, 10.9, 11.3)), e2 = easeOut(prog(t, 11.05, 11.45)), e3 = easeOut(prog(t, 11.2, 11.6))
    drawText("Nearwave", pt(960, 605 + 20 * (1 - e1)), 112, .bold, TEXT, alpha: e1 * fadeAll, kern: -1.5)
    drawText("Quick Share between Mac and Android", pt(960, 695 + 16 * (1 - e2)), 40, .regular, MUTED, alpha: e2 * fadeAll)
    if e3 > 0 {
        let label = "Free & open source"
        let w = textWidth(label, 30, .semibold) + 56
        let chip = CGRect(x: 960 - w / 2, y: 765 + 12 * (1 - e3), width: w, height: 54)
        ctx.setFillColor(rgb(ACCENT, 0.16 * e3 * fadeAll))
        ctx.addPath(CGPath(roundedRect: chip, cornerWidth: 27, cornerHeight: 27, transform: nil))
        ctx.fillPath()
        drawText(label, pt(chip.midX, chip.midY), 30, .semibold, 0x8FB2FF, alpha: e3 * fadeAll)
    }
}

// MARK: - Render

let out = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
let frames = Int((LENGTH * FPS).rounded())
var travel: CGFloat = 0
for i in 0..<frames {
    let t = Double(i) / FPS
    travel += pace(t) / CGFloat(FPS)
    let c = CGContext(data: nil, width: Int(W), height: Int(H), bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    c.translateBy(x: 0, y: H)
    c.scaleBy(x: 1, y: -1)
    ctx = c
    NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: true)
    frame(t, travel: travel)
    let url = out.appendingPathComponent(String(format: "f%04d.png", i))
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, c.makeImage()!, nil)
    CGImageDestinationFinalize(dest)
}
print("\(frames) frames in \(out.path)")
