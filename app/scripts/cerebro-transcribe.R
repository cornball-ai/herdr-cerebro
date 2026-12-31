#!/usr/bin/env -S Rscript --vanilla
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later

# Run on the selected SSH host. Audio arrives on stdin. Keep credentials here.
transcribe <- function() {
    config <- path.expand("~/.config/cerebro/speech.dcf")
    if (file.exists(config)) {
        settings <- as.list(read.dcf(config, all = TRUE))
        if (!is.null(settings$base)) gpu.ctl::host_base(settings$base)
    }
    if (!gpu.ctl::host_configured()) stop("Configure the private speech host.")
    input <- file("stdin", "rb")
    on.exit(close(input))
    limit <- 60L * 32000L + 44L
    bytes <- readBin(input, "raw", limit + 1L)
    if (length(bytes) <= 44L || length(bytes) > limit ||
        !identical(bytes[1:4], charToRaw("RIFF")) ||
        !identical(bytes[9:12], charToRaw("WAVE"))) stop("Expected WAV audio.")
    path <- tempfile(fileext = ".wav")
    on.exit(unlink(path), add = TRUE)
    writeBin(bytes, path)
    options(stt.timeout = 105)
    result <- stt.api::stt(path, source = "gpuhost")
    cat(jsonlite::toJSON(list(text = result$text), auto_unbox = TRUE))
}
transcribe()
