// Draws the Nearwave app icon: a blue squircle with a dot and three waves.
//
//   swift assets/make-icon.swift /tmp/icon.png       (2048 px on a Retina screen)
//   sips -z 1024 1024 /tmp/icon.png --out /tmp/icon.png
//   sips -z 512 512 /tmp/icon.png --out assets/icon-512.png   (the Dock icon while running)
//   AppIcon.icns: make an AppIcon.iconset with sips (16 to 512 px, @2x too), then
//   iconutil -c icns AppIcon.iconset -o assets/AppIcon.icns
import AppKit

let size: CGFloat = 1024
let image = NSImage(size: NSSize(width: size, height: size))
image.lockFocus()
let ctx = NSGraphicsContext.current!.cgContext

// macOS icon grid: the shape is 824 px, centered, with room for the shadow.
let inset: CGFloat = 100
let shape = CGRect(x: inset, y: inset, width: size - inset * 2, height: size - inset * 2)
let path = CGPath(roundedRect: shape, cornerWidth: 185, cornerHeight: 185, transform: nil)

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 28, color: NSColor(white: 0, alpha: 0.35).cgColor)
ctx.addPath(path)
ctx.setFillColor(NSColor.black.cgColor)
ctx.fillPath()
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(path)
ctx.clip()
let colors = [NSColor(srgbRed: 0x6B/255, green: 0xA0/255, blue: 0xFF/255, alpha: 1).cgColor,
              NSColor(srgbRed: 0x23/255, green: 0x5C/255, blue: 0xF0/255, alpha: 1).cgColor] as CFArray
let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: colors, locations: [0, 1])!
ctx.drawLinearGradient(gradient, start: CGPoint(x: shape.minX, y: shape.maxY), end: CGPoint(x: shape.maxX, y: shape.minY), options: [])

// Dot and waves going out to the right.
let origin = CGPoint(x: shape.minX + shape.width * 0.30, y: shape.midY)
ctx.setLineCap(.round)
for (i, r) in [0.20, 0.36, 0.52].enumerated() {
    let radius = shape.width * CGFloat(r)
    let alpha = 1.0 - CGFloat(i) * 0.22
    ctx.setStrokeColor(NSColor(white: 1, alpha: alpha).cgColor)
    ctx.setLineWidth(shape.width * 0.062)
    ctx.addArc(center: origin, radius: radius, startAngle: -0.85, endAngle: 0.85, clockwise: false)
    ctx.strokePath()
}
ctx.setFillColor(NSColor.white.cgColor)
let dot = shape.width * 0.075
ctx.fillEllipse(in: CGRect(x: origin.x - dot, y: origin.y - dot, width: dot * 2, height: dot * 2))
ctx.restoreGState()
image.unlockFocus()

let out = CommandLine.arguments[1]
let rep = NSBitmapImageRep(data: image.tiffRepresentation!)!
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
