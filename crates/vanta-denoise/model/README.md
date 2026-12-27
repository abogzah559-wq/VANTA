# DeepFilterNet 3

`enc.onnx`, `erb_dec.onnx` and `df_dec.onnx` are the model as its authors
publish it: `models/DeepFilterNet3_onnx.tar.gz` of
https://github.com/Rikorose/DeepFilterNet at
`7b14b895fe7fc42cab72b4a4c1e49c982bd6404b`, unpacked and otherwise as they
were. SHA-256 of that file:
`c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616`.

Copyright (c) 2021 Hendrik Schröter. "All code and model weights in this
repository are dual-licensed" under the MIT licence and the Apache Licence
2.0; the text is in `THIRD_PARTY.md`.

What else its `config.ini` says is in the code: 48 kHz, windows of 960
samples and hops of 480, 32 bands of at least 2 parts, 96 filtered parts, 5
hops to a filter, 2 hops ahead, a mean over 1 second.
