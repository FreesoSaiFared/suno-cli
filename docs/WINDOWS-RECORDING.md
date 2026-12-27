# Windows audio playback and recording

The CLI delegates audio playback and isolated capture to the authenticated Windows bridge already used by suno-creation-local.

Environment:
- SUNO_WINDOWS_BRIDGE_URL (optional; default http://100.105.204.108:18743)
- SUNO_WINDOWS_BRIDGE_TOKEN (optional override; on Windows the CLI reads %LOCALAPPDATA%\SunoTools\bridge-token.txt automatically; on other hosts supply the bearer token through this environment variable)
- ffmpeg on PATH for MP3 export

Commands:
- suno play-record <windows-user-profile-audio-file> --seconds 240 starts native Windows MCI playback and process-isolated WASAPI capture.
- Add --output ./take.mp3 to play-record to wait for completion and automatically encode the recording as MP3; add --import to copy it into Windows exports.
- suno record-start <playback_pid> --seconds 240 captures an already-running playback process.
- suno record-status <job_id> reads job state.
- suno record-list lists jobs.
- suno record-export <job_id> --output ./take.mp3 [--import] downloads WAV, encodes MP3 locally, and optionally copies the MP3 into %LOCALAPPDATA%\\SunoTools\\exports.

The bridge only accepts playback paths under the Windows user profile. On Windows, the CLI reads the existing bridge-token.txt file automatically; SUNO_WINDOWS_BRIDGE_TOKEN can override it. The token is never passed as a CLI argument or printed. No Suno generation credits are consumed by these recording commands.
