# Measurements by task

[Release findings](README.md) · [Interactive comparison](comparison.html) · [CSV of medians](measurements.csv) · [Method](method.md)

Each result is **elapsed milliseconds / peak MiB**. Lower values are better. The ratio divides baseline time by candidate time, so 2× means half the elapsed time. Each result is a median of fresh processes. Small differences can reflect scheduling or memory accounting. See the interactive comparison for CPU time and timing ranges.

## Repeatability

A lower or higher result requires a median at least 10% below or above the reference and the same direction in at least 5/6 of paired rounds. Other results are mixed. **Bold time ratios** mark command-line changes that passed both tests against the baseline. Fastest peer means the external program with the lowest median wall time on that task. Peak memory uses that same peer. Counts cover the command-line tasks, excluding PNG reopens and editor sessions. Several tasks share inputs, so these counts describe this corpus. The ImageMagick row uses compression level 1 on PNG exports.

| Cores | Reference | Tasks | Faster | Mixed | Slower | Lower peak | Mixed | Higher peak |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | Baseline | 56 | 50 | 6 | 0 | 27 | 29 | 0 |
| 4 | Fastest peer | 53 | 38 | 7 | 8 | 30 | 5 | 18 |
| 4 | ImageMagick | 29 | 29 | 0 | 0 | 29 | 0 | 0 |
| 1 | Baseline | 56 | 50 | 6 | 0 | 28 | 28 | 0 |
| 1 | Fastest peer | 53 | 35 | 8 | 10 | 29 | 4 | 20 |
| 1 | ImageMagick | 29 | 25 | 1 | 3 | 29 | 0 | 0 |

## Four cores · 12 repetitions

### Decode

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| JPEG 4:2:0 | 6.05 / 10.22 | 5.95 / 9.80 | 1.02× | ImageMagick 24.79 / 25.88 · djpeg 8.83 / 1.96 |
| Progressive JPEG | 8.04 / 12.12 | 7.83 / 11.73 | 1.03× | ImageMagick 37.17 / 25.83 · djpeg 20.74 / 5.64 |
| PNG · painting | 14.25 / 12.64 | 11.94 / 12.18 | **1.19×** | ImageMagick 38.97 / 25.61 · pngtopnm 47.20 / 6.11 |
| PNG · 10.5 MP | 92.03 / 43.89 | 84.86 / 44.39 | 1.08× | ImageMagick 269.89 / 148.34 · pngtopnm 359.96 / 32.52 |
| PNG · transparent UI | 6.82 / 11.80 | 6.92 / 12.32 | 0.99× | ImageMagick 36.34 / 36.12 |
| PNG · noise | 6.70 / 10.64 | 5.72 / 9.39 | **1.17×** | ImageMagick 21.39 / 18.77 · pngtopnm 25.07 / 4.66 |
| WebP · lossy | 57.79 / 10.91 | 32.84 / 9.83 | **1.76×** | ImageMagick 48.72 / 25.54 · dwebp 27.67 / 7.94 |
| WebP · lossy with alpha | 36.40 / 19.05 | 21.16 / 12.46 | **1.72×** | ImageMagick 30.98 / 31.90 · dwebp 11.02 / 13.17 |
| WebP · transparent painting | 125.09 / 30.37 | 64.07 / 18.48 | **1.95×** | ImageMagick 89.65 / 49.29 · dwebp 51.15 / 32.89 |
| WebP · lossless | 42.26 / 12.22 | 25.06 / 10.75 | **1.69×** | ImageMagick 43.12 / 25.59 · dwebp 26.13 / 14.25 |
| WebP · lossless UI | 7.64 / 11.11 | 5.62 / 11.41 | **1.36×** | ImageMagick 23.77 / 31.85 · dwebp 6.64 / 17.95 |
| GIF · still | 15.15 / 9.95 | 10.78 / 9.40 | **1.41×** | ImageMagick 42.79 / 30.22 |
| BMP · 24-bit | 38.71 / 74.87 | 31.34 / 43.12 | **1.24×** | ImageMagick 119.84 / 147.73 · bmptopnm 32.58 / 32.10 |
| BMP · 256 colours | 37.65 / 58.73 | 29.62 / 43.13 | **1.27×** | ImageMagick 133.28 / 187.96 · bmptopnm 27.13 / 12.09 |
| PBM · bitmap | 32.72 / 44.81 | 28.67 / 43.16 | **1.14×** | ImageMagick 89.81 / 87.77 |
| PGM · grayscale | 70.82 / 58.78 | 28.52 / 43.14 | **2.48×** | ImageMagick 91.60 / 87.74 |
| PPM · RGB | 160.57 / 74.92 | 29.14 / 43.15 | **5.51×** | ImageMagick 122.42 / 147.80 |
| JPEG · full 10.5 MP | 30.15 / 47.71 | 30.05 / 47.66 | 1.00× | ImageMagick 147.35 / 148.51 · djpeg 44.84 / 2.03 |
| JPEG · half-size preview | 17.33 / 18.82 | 16.83 / 17.43 | 1.03× | ImageMagick 59.46 / 43.47 · djpeg 32.29 / 2.05 |
| GIF · 24 frames | 91.28 / 39.67 | 64.74 / 39.80 | **1.41×** | ImageMagick 338.00 / 115.87 · FFmpeg 116.61 / 64.92 |
| JPEG XL · lossy | 69.29 / 21.92 | 58.24 / 21.97 | **1.19×** | djxl 25.72 / 22.86 |
| JPEG XL · lossless | 92.62 / 23.86 | 78.55 / 14.10 | **1.18×** | djxl 81.85 / 20.16 |
| JPEG XL · lossless UI | 57.24 / 44.56 | 44.61 / 37.22 | **1.28×** | djxl 48.27 / 53.61 |
| JPEG XL · large lossless | 1,362.74 / 90.21 | 327.61 / 39.46 | **4.16×** | djxl 353.08 / 60.18 |
| JPEG XL · large lossy | 273.31 / 90.78 | 218.31 / 90.48 | **1.25×** | djxl 61.28 / 67.68 |

### Export

For PNG, **ImageMagick** uses compression level 1 and **IM default** uses ImageMagick's default compression. Both strip metadata.

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| PNG · painting | 48.45 / 11.69 | 7.21 / 8.99 | **6.71×** | ImageMagick 116.98 / 23.85 · IM default 170.68 / 23.81 |
| JPEG · painting | 71.05 / 11.79 | 18.13 / 8.36 | **3.92×** | ImageMagick 31.55 / 23.32 · cjpeg 10.32 / 5.65 |
| PNG · UI | 15.84 / 18.64 | 7.10 / 11.80 | **2.23×** | ImageMagick 79.83 / 31.23 · IM default 93.59 / 31.15 |
| JPEG · UI | 93.98 / 18.72 | 11.28 / 11.49 | **8.33×** | ImageMagick 28.16 / 32.24 · cjpeg 11.01 / 7.96 |
| PNG · large painting | 327.83 / 74.76 | 43.84 / 43.89 | **7.48×** | ImageMagick 668.57 / 129.60 · IM default 2,669.01 / 129.52 |
| JPEG · large painting | 508.94 / 74.80 | 89.64 / 43.59 | **5.68×** | ImageMagick 162.28 / 128.62 · cjpeg 64.86 / 32.04 |
| PNG · WebP with alpha | 241.16 / 30.31 | 68.24 / 18.52 | **3.53×** | ImageMagick 344.38 / 49.34 · IM default 1,153.46 / 49.30 |
| PNG · large PPM | 451.30 / 74.84 | 41.54 / 43.73 | **10.86×** | ImageMagick 670.86 / 129.59 · IM default 2,672.77 / 129.60 · pnmtopng 706.68 / 2.77 |
| PNG · noise PPM | 40.48 / 9.81 | 6.49 / 7.21 | **6.23×** | ImageMagick 70.19 / 17.97 · IM default 77.18 / 17.98 · pnmtopng 71.19 / 2.75 |

### Reopen PNG

Both columns use the current reader. Only the writer of the PNG changes.

| Task | Baseline | Candidate | Ratio |
| --- | ---: | ---: | ---: |
| PNG · painting | 9.33 / 12.85 | 10.97 / 12.29 | **0.85×** |
| PNG · UI | 7.05 / 12.25 | 7.10 / 12.33 | 0.99× |
| PNG · large painting | 136.35 / 44.38 | 66.61 / 44.16 | **2.05×** |
| PNG · WebP with alpha | 57.03 / 17.38 | 28.24 / 17.31 | **2.02×** |
| PNG · large PPM | 136.74 / 44.30 | 66.90 / 44.24 | **2.04×** |
| PNG · noise PPM | 3.93 / 9.38 | 3.95 / 9.52 | 0.99× |

### Render

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| SVG · chart | 65.29 / 24.11 | 20.20 / 24.13 | **3.23×** | resvg 30.85 / 24.02 · rsvg-convert 87.22 / 32.32 |
| SVG · curves | 449.65 / 19.25 | 341.87 / 19.47 | **1.32×** | resvg 80.39 / 19.52 · rsvg-convert 132.51 / 26.23 |
| SVGZ · chart | 65.34 / 24.27 | 20.38 / 24.33 | **3.21×** | resvg 31.44 / 24.04 · rsvg-convert 88.74 / 32.36 |
| PDF · chart at 144 dpi | 70.88 / 20.83 | 13.59 / 20.72 | **5.21×** | pdftoppm 112.97 / 24.60 · pdftocairo 94.13 / 26.30 |

### Read text

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| Plain UTF-8 · 8 MiB | 14.67 / 12.78 | 10.65 / 12.67 | **1.38×** | iconv 29.03 / 1.60 |
| Text · 3.1M short lines | 29.92 / 26.39 | 16.87 / 19.97 | **1.77×** | iconv 47.05 / 1.66 |
| RTF | 4.45 / 5.54 | 2.31 / 5.66 | **1.93×** | Pandoc 367.92 / 180.12 · unrtf 122.76 / 6.59 · LibreOffice 1,077.89 / 220.89 |
| DOCX | 10.43 / 6.92 | 6.48 / 6.86 | **1.61×** | Pandoc 799.19 / 199.89 · docx2txt 28.03 / 8.50 · LibreOffice 996.26 / 220.83 |
| ODT | 6.97 / 6.64 | 3.91 / 6.64 | **1.78×** | Pandoc 489.29 / 220.32 · odt2txt 128.51 / 3.14 · LibreOffice 843.28 / 220.82 |
| EPUB | 6.23 / 6.82 | 3.45 / 6.73 | **1.80×** | Pandoc 852.11 / 187.99 |
| PDF · 100 pages | 61.44 / 8.66 | 36.65 / 8.27 | **1.68×** | pdftotext 52.47 / 17.97 |

### Tables

Only the 24,000-formula comparison requires all answers. The two limit tests check the same 50,000 computed and 94,000 unanswered formulas.

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| XLSX · values | 39.27 / 9.61 | 29.64 / 9.66 | **1.32×** | Gnumeric 171.49 / 40.08 · xlsx2csv 303.02 / 16.74 |
| ODS · values | 105.35 / 13.52 | 35.06 / 13.46 | **3.00×** | Gnumeric 211.92 / 39.16 |
| XLSX · 24,000 formulas | 42.01 / 17.88 | 26.52 / 14.91 | **1.58×** | Gnumeric 185.10 / 39.66 |
| XLSX · formula limit | 125.18 / 36.36 | 75.62 / 19.44 | **1.66×** | Editor builds only |
| ODS · formula limit | 219.61 / 42.96 | 86.28 / 26.73 | **2.55×** | Editor builds only |
| CSV · count records | 240.88 / 19.23 | 53.28 / 19.29 | **4.52×** | Miller 338.12 / 329.36 · csvtool 113.51 / 6.25 |
| CSV · build editable table | 244.21 / 63.19 | 73.63 / 39.04 | **3.32×** | Editor builds only |
| CSV · normalize CRLF | 34.95 / 20.14 | 25.40 / 20.16 | **1.38×** | dos2unix 83.33 / 1.43 |

### Archives

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| ZIP · list 30,000 files | 15.49 / 11.83 | 13.42 / 11.92 | **1.15×** | unzip 52.24 / 2.63 |
| ZIP · mixed members | 7.30 / 5.11 | 5.84 / 4.38 | **1.25×** | unzip 36.18 / 2.68 · 7-Zip 11.32 / 6.76 |
| ZIP · large member | 13.56 / 32.87 | 9.68 / 18.00 | **1.40×** | unzip 54.11 / 2.66 · 7-Zip 10.82 / 6.64 |

### Editor

Time ends at the usable frame or first complete graphics upload. Memory includes the rest of the terminal session under test.

| Task | Baseline | Candidate | Ratio |
| --- | ---: | ---: | ---: |
| CSV · 32 MiB | 218.07 / 74.68 | 141.50 / 70.05 | 1.54× |
| CSV · 8 MiB quoted cell | 40.29 / 28.11 | 30.69 / 24.08 | 1.31× |
| Text · 2.6 KiB | 1.55 / 8.11 | 1.51 / 8.29 | 1.03× |
| JavaScript | 2.09 / 9.38 | 2.00 / 9.22 | 1.04× |
| JavaScript · long lines | 4.39 / 9.68 | 4.25 / 9.52 | 1.03× |
| Text · 1 MiB | 3.17 / 9.21 | 2.64 / 9.39 | 1.20× |
| Log · 8 MiB | 13.25 / 17.38 | 8.94 / 17.29 | 1.48× |
| Text · 3.1M short lines | 27.57 / 30.95 | 15.41 / 24.74 | 1.79× |
| RTF · reader | 11.01 / 11.96 | 6.60 / 11.86 | 1.67× |
| DOCX · reader | 18.28 / 12.99 | 12.73 / 12.45 | 1.44× |
| ODT · reader | 14.03 / 12.51 | 9.35 / 12.44 | 1.50× |
| EPUB · reader | 13.06 / 12.92 | 9.45 / 12.81 | 1.38× |
| SVG · picture | 26.51 / 13.56 | 22.72 / 13.35 | 1.17× |
| PDF · page | 25.25 / 15.61 | 18.62 / 15.72 | 1.36× |
| DOCX · page | 37.07 / 18.71 | 32.84 / 19.04 | 1.13× |

### First edit

Time ends when the inserted λ first appears in PTY output. Peak RSS ends at that edit. Saving and checking every byte follow the measurement.

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| Text · 2.6 KiB | 3.48 / 7.80 | 2.23 / 8.02 | 1.56× | Vim 2.73 / 6.44 · GNU nano 9.28 / 3.19 |
| Log · 8 MiB | 14.09 / 17.13 | 9.66 / 17.15 | 1.46× | Vim 18.76 / 15.53 · GNU nano 46.86 / 16.20 |
| Text · 3.1M short lines | 27.61 / 30.70 | 14.80 / 24.47 | 1.87× | Vim 101.91 / 34.10 · GNU nano 273.73 / 291.20 |

## One core · 12 repetitions

### Decode

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| JPEG 4:2:0 | 9.32 / 9.75 | 9.17 / 9.26 | 1.02× | ImageMagick 29.59 / 25.82 · djpeg 9.13 / 1.98 |
| Progressive JPEG | 15.37 / 11.71 | 15.06 / 11.24 | 1.02× | ImageMagick 41.14 / 25.75 · djpeg 20.88 / 5.65 |
| PNG · painting | 17.33 / 12.42 | 14.99 / 11.78 | **1.16×** | ImageMagick 42.18 / 25.58 · pngtopnm 46.89 / 6.04 |
| PNG · 10.5 MP | 121.22 / 43.76 | 114.16 / 44.08 | 1.06× | ImageMagick 300.86 / 148.26 · pngtopnm 362.54 / 32.49 |
| PNG · transparent UI | 7.28 / 11.46 | 7.21 / 11.63 | 1.01× | ImageMagick 46.58 / 35.81 |
| PNG · noise | 7.95 / 10.28 | 6.89 / 8.89 | **1.15×** | ImageMagick 23.63 / 18.78 · pngtopnm 24.96 / 4.68 |
| WebP · lossy | 58.07 / 10.92 | 51.84 / 9.17 | **1.12×** | ImageMagick 52.51 / 25.48 · dwebp 32.25 / 8.09 |
| WebP · lossy with alpha | 36.90 / 19.02 | 26.06 / 11.84 | **1.42×** | ImageMagick 36.94 / 31.82 · dwebp 14.08 / 13.41 |
| WebP · transparent painting | 126.03 / 30.40 | 110.47 / 17.88 | **1.14×** | ImageMagick 100.43 / 49.35 · dwebp 65.41 / 33.05 |
| WebP · lossless | 43.07 / 12.18 | 25.00 / 10.68 | **1.72×** | ImageMagick 46.58 / 25.58 · dwebp 26.51 / 14.28 |
| WebP · lossless UI | 7.54 / 11.09 | 5.35 / 11.39 | **1.41×** | ImageMagick 29.30 / 31.80 · dwebp 6.45 / 18.01 |
| GIF · still | 15.55 / 10.01 | 10.70 / 9.45 | **1.45×** | ImageMagick 46.74 / 30.16 |
| BMP · 24-bit | 37.77 / 74.74 | 30.45 / 43.10 | **1.24×** | ImageMagick 150.51 / 147.77 · bmptopnm 31.84 / 31.98 |
| BMP · 256 colours | 37.72 / 58.79 | 29.37 / 43.21 | **1.28×** | ImageMagick 199.16 / 187.86 · bmptopnm 27.05 / 12.00 |
| PBM · bitmap | 33.11 / 44.81 | 28.52 / 43.17 | **1.16×** | ImageMagick 126.08 / 87.71 |
| PGM · grayscale | 71.07 / 58.85 | 27.95 / 43.22 | **2.54×** | ImageMagick 128.41 / 87.74 |
| PPM · RGB | 161.78 / 74.93 | 28.30 / 43.13 | **5.72×** | ImageMagick 152.70 / 147.77 |
| JPEG · full 10.5 MP | 51.22 / 46.66 | 50.96 / 46.56 | 1.01× | ImageMagick 178.47 / 148.56 · djpeg 45.82 / 1.94 |
| JPEG · half-size preview | 34.49 / 17.88 | 33.61 / 16.56 | 1.03× | ImageMagick 67.85 / 43.48 · djpeg 32.62 / 2.06 |
| GIF · 24 frames | 92.13 / 39.75 | 65.53 / 39.75 | **1.41×** | ImageMagick 343.36 / 115.85 · FFmpeg 130.95 / 64.07 |
| JPEG XL · lossy | 134.51 / 20.88 | 92.47 / 21.01 | **1.45×** | djxl 38.42 / 19.56 |
| JPEG XL · lossless | 297.74 / 21.84 | 257.73 / 11.85 | **1.16×** | djxl 260.11 / 17.73 |
| JPEG XL · lossless UI | 142.94 / 43.79 | 91.06 / 36.67 | **1.57×** | djxl 111.41 / 49.49 |
| JPEG XL · large lossless | 1,413.36 / 90.19 | 1,164.50 / 37.36 | **1.21×** | djxl 1,199.26 / 54.85 |
| JPEG XL · large lossy | 631.13 / 88.50 | 401.82 / 87.96 | **1.57×** | djxl 138.38 / 66.90 |

### Export

For PNG, **ImageMagick** uses compression level 1 and **IM default** uses ImageMagick's default compression. Both strip metadata.

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| PNG · painting | 48.29 / 11.72 | 12.21 / 8.65 | **3.95×** | ImageMagick 123.26 / 23.62 · IM default 177.11 / 23.65 |
| JPEG · painting | 71.86 / 11.66 | 40.58 / 8.25 | **1.77×** | ImageMagick 31.57 / 23.44 · cjpeg 10.16 / 5.62 |
| PNG · UI | 15.83 / 18.72 | 8.27 / 11.61 | **1.91×** | ImageMagick 90.56 / 31.19 · IM default 104.96 / 31.24 |
| JPEG · UI | 94.00 / 18.69 | 17.28 / 11.28 | **5.44×** | ImageMagick 27.72 / 32.23 · cjpeg 10.87 / 7.88 |
| PNG · large painting | 328.91 / 74.72 | 84.95 / 43.69 | **3.87×** | ImageMagick 729.24 / 129.00 · IM default 2,733.36 / 129.03 |
| JPEG · large painting | 516.05 / 74.81 | 272.02 / 43.39 | **1.90×** | ImageMagick 165.61 / 128.63 · cjpeg 65.69 / 32.05 |
| PNG · WebP with alpha | 242.69 / 30.37 | 132.39 / 17.86 | **1.83×** | ImageMagick 356.29 / 49.33 · IM default 1,166.62 / 49.36 |
| PNG · large PPM | 453.38 / 74.84 | 82.52 / 43.67 | **5.49×** | ImageMagick 727.14 / 129.00 · IM default 2,769.13 / 128.97 · pnmtopng 710.93 / 2.77 |
| PNG · noise PPM | 40.24 / 9.85 | 12.64 / 6.80 | **3.18×** | ImageMagick 74.47 / 17.76 · IM default 80.54 / 17.80 · pnmtopng 71.54 / 2.77 |

### Reopen PNG

Both columns use the current reader. Only the writer of the PNG changes.

| Task | Baseline | Candidate | Ratio |
| --- | ---: | ---: | ---: |
| PNG · painting | 9.70 / 12.32 | 12.32 / 11.68 | **0.79×** |
| PNG · UI | 7.45 / 11.83 | 7.49 / 11.70 | 0.99× |
| PNG · large painting | 148.53 / 43.98 | 77.67 / 43.93 | **1.91×** |
| PNG · WebP with alpha | 58.38 / 17.01 | 29.69 / 17.01 | **1.97×** |
| PNG · large PPM | 148.10 / 43.96 | 76.99 / 43.98 | **1.92×** |
| PNG · noise PPM | 4.02 / 8.91 | 3.89 / 8.92 | 1.03× |

### Render

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| SVG · chart | 66.16 / 24.10 | 20.51 / 24.14 | **3.23×** | resvg 31.22 / 24.04 · rsvg-convert 88.81 / 32.36 |
| SVG · curves | 455.57 / 19.32 | 348.51 / 19.49 | **1.31×** | resvg 81.47 / 19.52 · rsvg-convert 134.37 / 26.22 |
| SVGZ · chart | 66.91 / 24.33 | 20.92 / 24.41 | **3.20×** | resvg 31.45 / 24.10 · rsvg-convert 90.75 / 32.33 |
| PDF · chart at 144 dpi | 71.99 / 20.65 | 14.27 / 20.73 | **5.04×** | pdftoppm 114.16 / 24.56 · pdftocairo 95.35 / 26.29 |

### Read text

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| Plain UTF-8 · 8 MiB | 14.52 / 12.85 | 10.47 / 12.60 | **1.39×** | iconv 29.26 / 1.68 |
| Text · 3.1M short lines | 29.71 / 26.36 | 16.54 / 20.03 | **1.80×** | iconv 47.31 / 1.59 |
| RTF | 4.51 / 5.47 | 2.29 / 5.58 | **1.97×** | Pandoc 368.22 / 180.36 · unrtf 124.31 / 6.57 · LibreOffice 1,085.46 / 220.92 |
| DOCX | 10.36 / 6.89 | 6.48 / 6.87 | **1.60×** | Pandoc 808.99 / 200.08 · docx2txt 28.31 / 8.52 · LibreOffice 994.95 / 220.78 |
| ODT | 6.97 / 6.67 | 3.91 / 6.57 | **1.78×** | Pandoc 497.50 / 220.55 · odt2txt 132.55 / 3.18 · LibreOffice 862.08 / 220.90 |
| EPUB | 6.31 / 6.72 | 3.55 / 6.65 | **1.78×** | Pandoc 861.70 / 188.29 |
| PDF · 100 pages | 62.25 / 8.60 | 36.71 / 8.27 | **1.70×** | pdftotext 53.01 / 18.04 |

### Tables

Only the 24,000-formula comparison requires all answers. The two limit tests check the same 50,000 computed and 94,000 unanswered formulas.

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| XLSX · values | 39.82 / 9.54 | 29.76 / 9.59 | **1.34×** | Gnumeric 173.31 / 40.11 · xlsx2csv 309.14 / 16.71 |
| ODS · values | 105.95 / 13.61 | 35.05 / 13.43 | **3.02×** | Gnumeric 214.58 / 39.16 |
| XLSX · 24,000 formulas | 42.18 / 17.34 | 26.66 / 14.63 | **1.58×** | Gnumeric 187.29 / 39.77 |
| XLSX · formula limit | 126.62 / 36.10 | 77.10 / 20.79 | **1.64×** | Editor builds only |
| ODS · formula limit | 222.53 / 42.69 | 86.79 / 26.48 | **2.56×** | Editor builds only |
| CSV · count records | 242.41 / 19.24 | 53.40 / 19.23 | **4.54×** | Miller 501.44 / 220.45 · csvtool 116.01 / 6.23 |
| CSV · build editable table | 246.18 / 62.81 | 73.67 / 39.09 | **3.34×** | Editor builds only |
| CSV · normalize CRLF | 35.30 / 20.16 | 25.43 / 20.18 | **1.39×** | dos2unix 84.31 / 1.44 |

### Archives

| Task | Baseline | Candidate | Ratio | Other programs |
| --- | ---: | ---: | ---: | --- |
| ZIP · list 30,000 files | 15.24 / 11.75 | 13.17 / 12.01 | **1.16×** | unzip 51.81 / 2.68 |
| ZIP · mixed members | 7.12 / 5.09 | 5.64 / 4.36 | **1.26×** | unzip 36.28 / 2.62 · 7-Zip 10.99 / 6.79 |
| ZIP · large member | 13.89 / 32.86 | 10.12 / 17.98 | **1.37×** | unzip 54.25 / 2.67 · 7-Zip 11.05 / 6.60 |

## Encoded files

Sizes are KiB from the four-core run. PNG size differences preserve the decoded pixels between editor builds. The JPEG checks use quality 90 and 4:4:4.

| Export or render | Baseline | Candidate | Other programs |
| --- | ---: | ---: | --- |
| PNG · painting | 3,787.4 | 3,203.0 | ImageMagick 2,970.5 · IM default 3,102.7 |
| JPEG · painting | 772.3 | 772.3 | ImageMagick 753.0 · cjpeg 773.6 |
| PNG · UI | 172.9 | 172.9 | ImageMagick 127.5 · IM default 104.2 |
| JPEG · UI | 190.4 | 190.4 | ImageMagick 163.1 · cjpeg 189.8 |
| PNG · large painting | 26,964.4 | 19,796.4 | ImageMagick 17,538.1 · IM default 16,999.1 |
| JPEG · large painting | 3,462.5 | 3,462.5 | ImageMagick 3,358.2 · cjpeg 3,482.1 |
| PNG · WebP with alpha | 10,981.1 | 8,441.9 | ImageMagick 7,662.9 · IM default 7,606.6 |
| PNG · large PPM | 26,964.4 | 19,796.4 | ImageMagick 17,538.1 · IM default 16,999.1 · pnmtopng 17,576.5 |
| PNG · noise PPM | 2,305.7 | 2,305.7 | ImageMagick 2,306.0 · IM default 2,308.4 · pnmtopng 2,308.9 |
| SVG · chart | 79.9 | 79.9 | resvg 134.2 · rsvg-convert 23.3 |
| SVG · curves | 276.6 | 276.6 | resvg 245.2 · rsvg-convert 170.9 |
| SVGZ · chart | 79.9 | 79.9 | resvg 134.2 · rsvg-convert 23.3 |
| PDF · chart at 144 dpi | 79.9 | 79.9 | pdftoppm 20.8 · pdftocairo 20.8 |

### Decoded JPEG quality

RGB PSNR in dB against the original BMP. Higher values indicate less squared pixel error. Both editor builds wrote identical JPEG bytes.

| Image | CMeDit | Other encoders |
| --- | ---: | --- |
| JPEG · painting | 38.11 | ImageMagick 37.96 · cjpeg 38.10 |
| JPEG · UI | 45.00 | ImageMagick 44.91 · cjpeg 44.98 |
| JPEG · large painting | 44.63 | ImageMagick 44.23 · cjpeg 44.53 |

## Editing and navigation

Times in milliseconds on four cores. Each pair is **baseline / candidate**. For key timings, calculate the percentile within each session and take the median across sessions. All text and CSV runs check the saved contents.

| Task | Interaction | p50 | p95 | Save |
| --- | --- | ---: | ---: | ---: |
| CSV · 32 MiB | First cell | 0.299 / 0.276 | 0.383 / 0.378 | 13.602 / 14.057 |
| CSV · 32 MiB | Last cell | 0.219 / 0.366 | 0.317 / 0.683 | 13.602 / 14.057 |
| CSV · 8 MiB quoted cell | Move | 0.060 / 0.081 | — | 13.704 / 13.622 |
| CSV · 8 MiB quoted cell | Edit | 0.059 / 0.056 | — | 13.704 / 13.622 |
| Text · 2.6 KiB | Typing | 0.069 / 0.067 | 0.130 / 0.105 | 0.118 / 0.119 |
| JavaScript | Typing | 0.072 / 0.071 | 0.122 / 0.123 | 0.256 / 0.236 |
| JavaScript · long lines | Typing | 0.089 / 0.090 | 0.141 / 0.163 | 0.258 / 0.247 |
| Text · 1 MiB | Typing | 0.137 / 0.137 | 0.200 / 0.190 | 0.489 / 0.499 |
| Log · 8 MiB | Typing | 0.140 / 0.140 | 0.288 / 0.273 | 2.885 / 2.832 |
| Text · 3.1M short lines | Typing | 0.060 / 0.072 | 0.180 / 0.193 | 5.327 / 5.378 |
| RTF · reader | Page down | 0.138 / 0.138 | 0.264 / 0.226 | — |
| DOCX · reader | Page down | 0.190 / 0.197 | 0.315 / 0.324 | — |
| ODT · reader | Page down | 0.256 / 0.252 | 0.330 / 0.337 | — |
| EPUB · reader | Page down | 0.238 / 0.214 | 0.329 / 0.309 | — |

### Typing follow-up

These [additional sessions](key-latency.json) use the same inputs and builds. Each time is **baseline / candidate** in ms. The key column measures typing in the last cell of the large CSV, movement beside the quoted cell, or typing in text. The last column counts paired sessions with higher median key latency in the candidate. The original comparisons and CSV of medians exclude this follow-up.

| Cores | File | Open | Key p50 | Slower pairs |
| ---: | --- | ---: | ---: | ---: |
| 4 | CSV · 32 MiB | 217.20 / 141.01 | 0.2135 / 0.2824 | 10 / 24 |
| 4 | CSV · 8 MiB quoted cell | 40.35 / 30.41 | 0.0577 / 0.0587 | 13 / 24 |
| 4 | Text · 2.6 KiB | 1.67 / 1.61 | 0.0676 / 0.0673 | 10 / 24 |
| 4 | JavaScript | 2.12 / 2.00 | 0.0714 / 0.0706 | 7 / 24 |
| 4 | JavaScript · long lines | 4.37 / 4.26 | 0.0878 / 0.0900 | 17 / 24 |
| 4 | Text · 1 MiB | 3.17 / 2.68 | 0.1378 / 0.1391 | 15 / 24 |
| 4 | Log · 8 MiB | 13.52 / 9.11 | 0.1411 / 0.1413 | 11 / 24 |
| 4 | Text · 3.1M short lines | 27.33 / 14.56 | 0.0613 / 0.0721 | 21 / 24 |
| 1 | CSV · 32 MiB | 219.92 / 143.36 | 0.2958 / 0.2623 | 9 / 24 |
| 1 | CSV · 8 MiB quoted cell | 40.95 / 31.45 | 0.0600 / 0.0606 | 16 / 24 |
| 1 | Text · 2.6 KiB | 1.63 / 1.62 | 0.0713 / 0.0710 | 9 / 24 |
| 1 | JavaScript | 2.16 / 2.05 | 0.0753 / 0.0744 | 7 / 24 |
| 1 | JavaScript · long lines | 4.36 / 4.26 | 0.0932 / 0.0949 | 22 / 24 |
| 1 | Text · 1 MiB | 3.15 / 2.65 | 0.1417 / 0.1430 | 15 / 24 |
| 1 | Log · 8 MiB | 14.52 / 10.53 | 0.1448 / 0.1450 | 12 / 24 |
| 1 | Text · 3.1M short lines | 28.19 / 15.46 | 0.0633 / 0.0754 | 22 / 24 |

## Heap usage per document

All values in KiB, measured with a separate single-threaded build after one warm-up. Open measures the live Rust allocations at the end of loading. Requested adds up all allocation requests during loading, including the new capacity of every reallocation. The editor opens the first sheet and prepares the CSV table. It loads SVG source, ZIP listings and the normal JPEG preview. Every measured close returned the counter to its starting value.

Adding the retained bytes for nine documents gives **114.0 MiB** for the baseline and **86.4 MiB** for the candidate. This is a sum of individual document allocations, excluding terminal state and later rendering. The example uses `orders.csv`, `readings.txt`, `log.docx`, `multi.ods`, `alpha.webp`, `photo-0.jxl`, `photo-prog.jpg`, `screen.png`, `tree.zip`.

| Input | Baseline open | Candidate open | Baseline requested | Candidate requested |
| --- | ---: | ---: | ---: | ---: |
| `orders.csv` | 57,688.2 | 36,414.4 | 106,042.8 | 76,950.5 |
| `readings.txt` | 22,475.8 | 16,117.3 | 30,034.5 | 16,249.4 |
| `orders.ods` | 2,917.9 | 1,520.9 | 27,945.9 | 24,381.2 |
| `orders.xlsx` | 2,918.3 | 1,521.4 | 17,538.6 | 13,294.5 |
| `multi.xlsx` | 2,007.1 | 1,362.9 | 136,113.1 | 60,612.0 |
| `multi.ods` | 2,006.3 | 1,362.1 | 158,598.8 | 77,874.2 |
| `totals.xlsx` | 958.2 | 626.2 | 52,018.4 | 25,857.2 |
| `log.pdf` | 813.4 | 764.3 | 138,151.1 | 84,477.2 |
| `chart.pdf` | 37.8 | 25.0 | 806.9 | 762.1 |
| `tree.zip` | 2,388.3 | 2,378.9 | 17,045.7 | 13,426.3 |
| `log.docx` | 562.4 | 558.3 | 12,568.6 | 11,068.0 |
| `log.odt` | 546.0 | 541.9 | 3,172.1 | 2,768.7 |
| `log.rtf` | 981.3 | 977.2 | 2,866.7 | 1,830.8 |
| `log.epub` | 557.6 | 554.1 | 3,435.4 | 3,101.7 |
| `large-member.zip` | 0.6 | 0.6 | 2.6 | 2.6 |
| `log.txt` | 8,704.0 | 8,704.0 | 9,104.0 | 8,804.0 |
| `alpha.webp` | 13,417.8 | 13,417.8 | 34,006.7 | 14,614.7 |
| `anim.gif` | 30,425.2 | 30,425.2 | 46,811.6 | 37,905.2 |
| `chart.svg` | 297.6 | 297.6 | 582.0 | 582.0 |
| `chart.svgz` | 297.6 | 297.6 | 1,332.2 | 1,332.2 |
| `curves.svg` | 249.6 | 249.6 | 488.1 | 488.1 |
| `indexed.bmp` | 40,960.2 | 40,960.2 | 73,728.3 | 41,024.3 |
| `large.bmp` | 40,960.2 | 40,960.2 | 106,496.3 | 41,020.3 |
| `large.jpg` | 10,240.3 | 10,240.3 | 18,621.3 | 13,309.6 |
| `large.pbm` | 40,960.2 | 40,960.2 | 45,056.3 | 41,024.3 |
| `large.pgm` | 40,960.2 | 40,960.2 | 73,728.3 | 41,024.3 |
| `large.png` | 40,960.2 | 40,960.2 | 78,132.6 | 78,132.6 |
| `large.ppm` | 40,960.2 | 40,960.2 | 106,496.3 | 41,020.3 |
| `noise.png` | 3,072.2 | 3,072.2 | 11,409.8 | 5,525.9 |
| `noise.ppm` | 3,072.2 | 3,072.2 | 11,264.3 | 3,135.3 |
| `payload.zip` | 1.2 | 1.2 | 6.3 | 6.2 |
| `photo-0.jxl` | 5,070.2 | 5,070.2 | 43,007.2 | 24,908.2 |
| `photo-1.jxl` | 5,070.2 | 5,070.2 | 27,288.9 | 26,730.5 |
| `photo-420.jpg` | 5,070.2 | 5,070.2 | 7,251.0 | 5,858.4 |
| `photo-lossless.webp` | 5,070.3 | 5,070.3 | 13,442.2 | 7,417.5 |
| `photo-lossy.webp` | 5,070.2 | 5,070.2 | 9,049.4 | 5,744.2 |
| `photo-prog.jpg` | 5,070.2 | 5,070.2 | 11,348.2 | 9,898.1 |
| `photo.bmp` | 5,070.2 | 5,070.2 | 13,262.3 | 5,134.1 |
| `photo.gif` | 5,070.2 | 5,070.2 | 9,166.6 | 6,387.0 |
| `photo.png` | 5,070.2 | 5,070.2 | 16,192.4 | 11,159.1 |
| `screen-0.jxl` | 8,100.2 | 8,100.2 | 61,500.9 | 49,799.4 |
| `screen-alpha.webp` | 8,100.3 | 8,100.3 | 19,407.5 | 8,343.6 |
| `screen-lossless.webp` | 8,100.3 | 8,100.3 | 8,125.6 | 8,120.2 |
| `screen.bmp` | 8,100.2 | 8,100.2 | 24,484.3 | 8,162.2 |
| `screen.png` | 8,100.2 | 8,100.2 | 8,473.6 | 8,334.2 |
| `tiles-0.jxl` | 26,547.6 | 26,547.6 | 284,360.6 | 192,093.2 |
| `tiles-1.jxl` | 26,547.6 | 26,547.6 | 128,479.8 | 125,724.9 |

## Bundled artwork

Four cores and 6 runs. These inputs enlarge the repository's workshop artwork. Each entry is **elapsed milliseconds / peak MiB**.

| Task | Baseline | Candidate | Other programs |
| --- | ---: | ---: | --- |
| Decode · JPEG 4:2:0 | 4.76 / 9.50 | 4.55 / 9.36 | ImageMagick 21.45 / 25.79 · djpeg 4.83 / 1.97 |
| Decode · PNG · artwork | 7.89 / 9.81 | 7.63 / 9.93 | ImageMagick 31.56 / 25.67 · pngtopnm 39.67 / 6.01 |
| Decode · PNG · 10.5 MP | 50.06 / 47.81 | 49.21 / 47.23 | ImageMagick 205.57 / 148.31 · pngtopnm 294.64 / 32.50 |
| Decode · WebP · lossy | 23.57 / 9.94 | 16.84 / 9.46 | ImageMagick 26.32 / 25.66 · dwebp 7.19 / 7.45 |
| Decode · WebP · lossless | 26.69 / 8.74 | 17.12 / 9.08 | ImageMagick 32.53 / 25.62 · dwebp 15.55 / 12.66 |
| Decode · JPEG XL · lossy | 55.01 / 21.65 | 39.37 / 21.84 | djxl 18.62 / 22.64 |
| Decode · JPEG XL · lossless | 84.36 / 22.28 | 64.95 / 12.31 | djxl 90.11 / 18.64 |
| Decode · JPEG XL · large lossless | 1,199.42 / 84.31 | 252.18 / 34.35 | djxl 291.04 / 54.79 |
| Export · PNG · artwork | 27.96 / 11.67 | 9.45 / 9.19 | ImageMagick 65.60 / 23.87 · IM default 189.66 / 23.81 |
| Export · PNG · large artwork | 175.20 / 74.95 | 58.68 / 44.20 | ImageMagick 399.84 / 129.59 · IM default 1,072.51 / 129.64 |
| Export · JPEG · large artwork | 470.94 / 74.77 | 72.58 / 43.56 | ImageMagick 123.36 / 128.56 · cjpeg 53.42 / 32.12 |

The same artwork shows how file sizes and reopen times can change with content. Sizes are KiB. Both reopen times use the candidate decoder in a fresh process. JPEG output is checked for quality and sampling separately from PNG.

| Export | Baseline | Candidate | Other programs | PNG reopen ms, baseline / candidate |
| --- | ---: | ---: | --- | ---: |
| PNG · artwork | 1,590.5 | 1,590.5 | ImageMagick 885.2 · IM default 727.3 | 11.50 / 11.43 |
| PNG · large artwork | 8,339.0 | 8,339.0 | ImageMagick 3,878.5 · IM default 2,959.0 | 68.83 / 69.49 |
| JPEG · large artwork | 847.7 | 847.7 | ImageMagick 796.0 · cjpeg 866.8 | — |
