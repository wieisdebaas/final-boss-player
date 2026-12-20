# Cast plays the original file

A Cast session serves the current file to the Cast device and keeps Final Boss as the controller. The device fetches that file; nothing is transcoded. A file the device cannot play fails with an error and playback continues on this computer. Transcoding would cover more formats, but it would add an encoder, constant CPU, and stop a seek from being a jump inside the file.
