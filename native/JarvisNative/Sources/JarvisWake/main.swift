// Experimental wake word (ADR-025). Listens to the microphone and recognises speech ON THIS MAC ONLY
// (Apple's on-device recogniser; if the Mac cannot do that, this helper refuses to run instead of sending
// audio to Apple). When someone says "Jarvis ..." it prints one line to standard output:
//     HEARD <what was said after the word Jarvis>
// and nothing else: no audio and no other text leaves this process. The core starts it only while the owner
// has switched the wake word on, and stops it when it is switched off.
import AVFoundation
import Foundation
import Speech

let wakeWord = "jarvis"
let quietAfterSpeechSeconds = 1.3
let restartAfterSeconds = 45.0

func fail(_ message: String, _ code: Int32) -> Never {
    FileHandle.standardError.write(Data(("jarvis-wake: " + message + "\n").utf8))
    exit(code)
}

/// How many single-letter edits turn `a` into `b` (recognisers often hear "Jarvis" as "Garvis" or "Gervis").
func editDistance(_ a: [Character], _ b: [Character]) -> Int {
    if a.isEmpty { return b.count }
    if b.isEmpty { return a.count }
    var previous = Array(0...b.count)
    for i in 1...a.count {
        var row = [i] + Array(repeating: 0, count: b.count)
        for j in 1...b.count {
            row[j] = min(previous[j] + 1, row[j - 1] + 1, previous[j - 1] + (a[i - 1] == b[j - 1] ? 0 : 1))
        }
        previous = row
    }
    return previous[b.count]
}

/// The words said after the wake word in `text`, or nil when the wake word was not said. The wake word
/// has to be one of the first four words, and a close mishearing of it (two letters off) counts.
func commandAfterWakeWord(_ text: String) -> String? {
    let separators = CharacterSet(charactersIn: " ,.:;!?-")
    let words = text.lowercased().components(separatedBy: separators).filter { !$0.isEmpty }
    for (i, word) in words.prefix(4).enumerated() where word.count >= 4 {
        if editDistance(Array(word), Array(wakeWord)) <= 2 {
            return words[(i + 1)...].joined(separator: " ")
        }
    }
    return nil
}

/// The first language the owner prefers that this Mac can recognise on the device (Italian for an
/// Italian system), then the current locale; nil when none can.
func pickRecognizer() -> SFSpeechRecognizer? {
    var locales = Locale.preferredLanguages.map { Locale(identifier: $0) }
    locales.append(Locale.current)
    for locale in locales {
        if let recognizer = SFSpeechRecognizer(locale: locale), recognizer.supportsOnDeviceRecognition {
            return recognizer
        }
    }
    return nil
}

final class Listener {
    private let engine = AVAudioEngine()
    private let recognizer: SFSpeechRecognizer
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var latest = ""
    private var timer: Timer?
    private var startedAt = Date()

    init(recognizer: SFSpeechRecognizer) { self.recognizer = recognizer }

    func start() throws {
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { [weak self] buffer, _ in
            self?.request?.append(buffer)
        }
        engine.prepare()
        try engine.start()
        beginTask()
    }

    private func beginTask() {
        task?.cancel()
        let req = SFSpeechAudioBufferRecognitionRequest()
        req.shouldReportPartialResults = true
        req.requiresOnDeviceRecognition = true
        req.taskHint = .dictation
        req.contextualStrings = ["Jarvis"]
        request = req
        latest = ""
        startedAt = Date()
        task = recognizer.recognitionTask(with: req) { [weak self] result, error in
            guard let self = self else { return }
            if let result = result {
                self.latest = result.bestTranscription.formattedString
                self.scheduleCheck()
            }
            if error != nil { DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { self.beginTask() } }
        }
    }

    /// After a short silence, decide whether what was heard started with the wake word.
    private func scheduleCheck() {
        DispatchQueue.main.async {
            self.timer?.invalidate()
            self.timer = Timer.scheduledTimer(withTimeInterval: quietAfterSpeechSeconds, repeats: false) { _ in
                if let command = commandAfterWakeWord(self.latest), !command.isEmpty {
                    print("HEARD " + command)
                    fflush(stdout)
                    self.beginTask()
                } else if Date().timeIntervalSince(self.startedAt) > restartAfterSeconds {
                    self.beginTask()
                }
            }
        }
    }
}

var keepAlive: Listener?

SFSpeechRecognizer.requestAuthorization { status in
    DispatchQueue.main.async {
        guard status == .authorized else { fail("speech recognition is not allowed (System Settings, Privacy)", 2) }
        guard let recognizer = pickRecognizer() else {
            fail("this Mac cannot recognise speech on the device, so the wake word stays off", 3)
        }
        AVCaptureDevice.requestAccess(for: .audio) { granted in
            DispatchQueue.main.async {
                guard granted else { fail("the microphone is not allowed (System Settings, Privacy)", 4) }
                let listener = Listener(recognizer: recognizer)
                do { try listener.start() } catch { fail("cannot start listening: \(error)", 5) }
                keepAlive = listener  // lives as long as the process
            }
        }
    }
}

RunLoop.main.run()
