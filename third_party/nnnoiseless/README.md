# nnnoiseless, as VANTA uses it

The library of https://github.com/jneem/nnnoiseless 0.5.2 (BSD-3-Clause,
`COPYING`), taken from crates.io, with its network's weights (`weights.rnn`,
Xiph's RNNoise). Not here: its program, the C interface, the training, the
`DenoiseSignal` adapter, the examples and the tests of those.

Changed: the Fourier transforms (`src/features.rs`). `easyfft` keeps its
plans and its memory for each thread and takes them the first time a thread
comes; Windows' audio engine calls from threads of its own, where no memory
may be taken. Here a state has its own from the beginning (`realfft`, which
`easyfft` uses too). `std`'s `OnceLock` is in the place of `once_cell`.
