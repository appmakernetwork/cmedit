# Fast pictures over SSH

CMeDit opened **35 SVG and SVGZ files on one shared CPU core** with
the editor limited to 40 MiB of virtual address space. Every one of
210 opens delivered the same pixels as an uncapped render. The editor’s
highest peak resident memory was **28.98 MiB**.

On a 10 Mbit/s OpenSSH link with a 40 ms round trip, the median preview
arrived in 95 ms and the complete graphic in 345 ms. With SSH compression
enabled, those times fell to 69 ms and 284 ms.
[Explore the memory test](comparison.html#limited).

## Time to a complete graphic

In a separate comparison on six SVGs, CMeDit delivered the complete
graphic sooner than both Chafa 1.14.5 and timg 1.6.0 in **191 of 192
paired rounds**. It used less peak resident memory in all 192.
The tests used one and four cores, with SSH compression on and off.

| One core, SSH compression off | Median time | Median peak RSS |
| --- | ---: | ---: |
| CMeDit | 373 ms | 12.8 MiB |
| Chafa | 2,206 ms | 32.5 MiB |
| timg | 585 ms | 70.1 MiB |

The figures cover delivery to the terminal. Login, physical screen
painting and the memory of SSH and the operating system are excluded.
The viewers select their own image sizes and encodings. Six of seven
drawings passed the shared thumbnail check. The JPEG over SSH
favoured timg, which sent fewer bytes.
[See all four configurations](tables.md#common-svgs-over-ssh).

## From SVG to PNG

In a four-core command-line benchmark across 35 SVG and SVGZ files,
CMeDit’s renderer and PNG writer achieved a median **2.9× speedup
over resvg 0.45.1** and **7.3× over librsvg 2.60.0**. Median peak
resident memory savings were 35% and 60% respectively. CMeDit wrote
larger PNGs, by a median 23% and 68%. [Compare exports](comparison.html#svg)
or [see how the renderers perform without PNG encoding](comparison.html#native).

## JPEG and PNG with no third-party Rust crates in the editor

On four cores, CMeDit decoded 55 full-resolution JPEGs to the same RGBA
pixels as Rust’s `image` 0.25.10. It finished sooner in all 660 paired
trials. On two 12 MP camera photographs, it took 10–14 ms and used
37–38% less peak resident memory.

CMeDit also opened **35 of 36 PNGs clearly faster** than both `image`
and direct `png` 0.18.1 with identical RGBA output. The remaining file
was close. Direct `png` usually used less peak memory. These clocks
include warm file reads and end when the pixels are available.
[Compare JPEG](comparison.html#jpeg) · [Compare PNG](comparison.html#file).

## Test conditions

These results come from one Linux machine with an Intel Core i9-10850K.
The OpenSSH tests used authenticated local connections with controlled
bandwidth and latency. A process limit does not describe the memory
needed for a whole VM. A clear speed win requires a median at least
10% lower and a faster result in at least five sixths of paired rounds.
Results depend on the artwork and terminal.
Text on a path and some colour and filter effects still differ between
renderers. [Read the accuracy audit](README.md#where-svg-still-differs)
and [reproduce the measurements](method.md).
