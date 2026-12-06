import AVFoundation
import Foundation

let sampleRate = 16_000.0
let engine = AVAudioEngine()
let outputLock = NSLock()
let sequenceLock = NSLock()
var sequence: UInt64 = 0
let startedAt = ProcessInfo.processInfo.systemUptime

func fail(_ message: String, _ code: Int32) -> Never {
    FileHandle.standardError.write(Data(("jarvis-mic: " + message + "\n").utf8))
    exit(code)
}

func appendLE<T: FixedWidthInteger>(_ value: T, to data: inout Data) {
    var littleEndian = value.littleEndian
    withUnsafeBytes(of: &littleEndian) { data.append(contentsOf: $0) }
}

func emit(_ buffer: AVAudioPCMBuffer) {
    guard let raw = buffer.audioBufferList.pointee.mBuffers.mData else { return }
    let bytes = Int(buffer.frameLength) * MemoryLayout<Int16>.size
    guard bytes > 0 else { return }

    sequenceLock.lock()
    let seq = sequence
    sequence += 1
    sequenceLock.unlock()

    var frame = Data("JAF1".utf8)
    appendLE(seq, to: &frame)
    appendLE(UInt64((ProcessInfo.processInfo.systemUptime - startedAt) * 1000), to: &frame)
    appendLE(UInt32(sampleRate), to: &frame)
    appendLE(UInt32(buffer.frameLength), to: &frame)
    frame.append(Data(bytes: raw, count: bytes))

    outputLock.lock()
    do {
        try FileHandle.standardOutput.write(contentsOf: frame)
    } catch {
        outputLock.unlock()
        fail("the audio stream closed while capturing", 6)
    }
    outputLock.unlock()
}

func startCapture() {
    let input = engine.inputNode
    let inputFormat = input.outputFormat(forBus: 0)
    guard inputFormat.sampleRate > 0,
          let outputFormat = AVAudioFormat(
            commonFormat: .pcmFormatInt16,
            sampleRate: sampleRate,
            channels: 1,
            interleaved: true
          ),
          let converter = AVAudioConverter(from: inputFormat, to: outputFormat) else {
        fail("the microphone audio format is unavailable", 3)
    }

    input.installTap(onBus: 0, bufferSize: 2048, format: inputFormat) { buffer, _ in
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * sampleRate / inputFormat.sampleRate + 64)
        guard let output = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: capacity) else { return }
        var supplied = false
        var conversionError: NSError?
        let status = converter.convert(to: output, error: &conversionError) { _, inputStatus in
            guard !supplied else {
                inputStatus.pointee = .noDataNow
                return nil
            }
            supplied = true
            inputStatus.pointee = .haveData
            return buffer
        }
        if conversionError != nil || status == .error {
            fail("the microphone audio could not be converted", 4)
        }
        emit(output)
    }

    engine.prepare()
    do {
        try engine.start()
    } catch {
        fail("the microphone could not be started: \(error)", 5)
    }
}

func authorizeAndCapture() {
    switch AVCaptureDevice.authorizationStatus(for: .audio) {
    case .authorized:
        startCapture()
    case .notDetermined:
        AVCaptureDevice.requestAccess(for: .audio) { granted in
            DispatchQueue.main.async {
                guard granted else { fail("microphone access was denied in macOS settings", 2) }
                startCapture()
            }
        }
    case .denied, .restricted:
        fail("microphone access is not allowed in macOS settings", 2)
    @unknown default:
        fail("microphone authorization status is unavailable", 2)
    }
}

authorizeAndCapture()
RunLoop.main.run()
