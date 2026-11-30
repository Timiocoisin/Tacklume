import AppKit
import Vision

public enum Recognition {
  public static func text(in image: CGImage) throws -> String {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    let supported = try request.supportedRecognitionLanguages()
    request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].filter { supported.contains($0) }
    request.automaticallyDetectsLanguage = true
    try VNImageRequestHandler(cgImage: image, options: [:]).perform([request])
    // Vision usually returns reading order; explicitly group lines, then sort left-to-right.
    let observations = (request.results ?? []).sorted { a, b in
      if abs(a.boundingBox.midY - b.boundingBox.midY) > min(
        a.boundingBox.height, b.boundingBox.height) * 0.5
      {
        return a.boundingBox.midY > b.boundingBox.midY
      }
      return a.boundingBox.minX < b.boundingBox.minX
    }
    return observations.compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
  }
  public static func rectangles(in image: CGImage) -> [CGRect] {
    let request = VNDetectRectanglesRequest()
    request.maximumObservations = 24
    request.minimumConfidence = 0.75
    request.minimumSize = 0.08
    request.minimumAspectRatio = 0.08
    guard (try? VNImageRequestHandler(cgImage: image, options: [:]).perform([request])) != nil
    else { return [] }
    return (request.results ?? []).map { observation in
      let r = observation.boundingBox
      return CGRect(
        x: r.minX * CGFloat(image.width), y: (1 - r.maxY) * CGFloat(image.height),
        width: r.width * CGFloat(image.width), height: r.height * CGFloat(image.height))
    }
  }
}
