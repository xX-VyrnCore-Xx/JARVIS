# JARVIS wake word (ADR-049). Windows' own offline recogniser listens to the default microphone; nothing leaves
# this PC. A phrase that starts with "Jarvis" is printed as one line: HEARD <the words after it>.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$engine = New-Object System.Speech.Recognition.SpeechRecognitionEngine
$engine.SetInputToDefaultAudioDevice()
$engine.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar))
Register-ObjectEvent -InputObject $engine -EventName SpeechRecognized -SourceIdentifier JarvisHeard | Out-Null
$engine.RecognizeAsync([System.Speech.Recognition.RecognizeMode]::Multiple)
[Console]::Out.WriteLine('READY')
[Console]::Out.Flush()
while ($true) {
  $e = Wait-Event -SourceIdentifier JarvisHeard
  $r = $e.SourceEventArgs.Result
  Remove-Event -EventIdentifier $e.EventIdentifier
  if ($r.Confidence -ge 0.45 -and $r.Text -match '^(?i)\s*jarvis[\s,.:;!?-]+(\S.*)$') {
    [Console]::Out.WriteLine('HEARD ' + $Matches[1])
    [Console]::Out.Flush()
  }
}
