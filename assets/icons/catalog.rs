// Extracted by tools/artwork.py from Cmedit.Icons.
icon_set! {
    Folder, "Folder", '▰', [242,177,52];
    FolderUp, "Parent folder", '▲', [242,177,52];
    File, "File", '□', [138,150,163];
    Text, "Text file", '■', [107,122,138] => "txt" | "text" | "nfo" | "rst" | "adoc" | "asciidoc" | "org" | "tex" | "bib" | "diff" | "patch" | "1" | "man";
    Markdown, "Markdown document", '■', [74,94,120] => "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx";
    Code, "Source code", '■', [92,107,192] => "java" | "kt" | "kts" | "scala" | "sc" | "swift" | "rb" | "php" | "pl" | "pm" | "lua" | "r" | "jl" | "dart" | "ex" | "exs" | "erl" | "hrl" | "clj" | "cljs" | "cljc" | "elm" | "ml" | "mli" | "fs" | "fsx" | "fsi" | "cs" | "vb" | "zig" | "nim" | "d" | "asm" | "s" | "f" | "f90" | "f95" | "groovy" | "tcl" | "vim" | "el" | "lisp" | "lsp" | "scm" | "ss" | "rkt" | "hx" | "ftl" | "jinja" | "jinja2" | "j2" | "proto" | "graphql" | "gql" | "sol" | "v" | "sv" | "vhd" | "vhdl" | "awk" | "sed" | "purs" | "idr" | "agda" | "lean" | "coffee" | "pas" | "ada" | "adb" | "cob";
    Haskell, "Haskell source", '■', [110,79,168] => "hs" | "lhs" | "hsc" | "hs-boot" | "cabal";
    Python, "Python source", '■', [52,114,176] => "py" | "pyw" | "pyi" | "pyx" | "ipynb";
    JavaScript, "JavaScript source", '■', [232,185,16] => "js" | "mjs" | "cjs" | "jsx";
    TypeScript, "TypeScript source", '■', [49,120,198] => "ts" | "tsx" | "mts" | "cts";
    C, "C/C++ source", '■', [27,95,158] => "c" | "h" | "cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "m" | "mm" | "ino" | "cu";
    Rust, "Rust source", '■', [200,75,36] => "rs";
    Go, "Go source", '■', [0,163,204] => "go";
    Shell, "Shell script", '■', [58,71,82] => "sh" | "bash" | "zsh" | "fish" | "ksh" | "csh" | "ps1" | "psm1" | "bat" | "cmd";
    Html, "HTML document", '■', [227,85,43] => "html" | "htm" | "xhtml" | "shtml" | "vue" | "svelte" | "astro" | "erb" | "hbs" | "mustache";
    Xml, "XML document", '■', [176,106,30] => "xml" | "xsl" | "xslt" | "xsd" | "dtd" | "plist" | "rss" | "atom" | "xaml" | "csproj" | "fsproj" | "vcxproj" | "resx" | "wsdl";
    Css, "Style sheet", '■', [123,76,196] => "css" | "scss" | "sass" | "less" | "styl";
    Sql, "SQL script", '■', [217,128,11] => "sql" | "psql" | "pgsql" | "ddl";
    Json, "JSON data", '■', [168,138,16] => "json" | "jsonc" | "json5" | "geojson" | "ndjson" | "jsonl" | "webmanifest" | "har";
    Config, "Configuration", '■', [96,112,128] => "yaml" | "yml" | "toml" | "ini" | "conf" | "cfg" | "config" | "properties" | "env" | "lock" | "editorconfig" | "gitignore" | "gitattributes" | "gitmodules" | "service" | "desktop" | "reg" | "rc";
    Build, "Build file", '■', [78,122,92] => "mk" | "mak" | "cmake" | "gradle" | "bazel" | "bzl" | "ninja" | "nix" | "dockerfile" | "sbt" | "pom";
    License, "Licence", '■', [184,138,28];
    Log, "Log file", '■', [95,125,139] => "log" | "out" | "err";
    Csv, "CSV table", '■', [34,160,90] => "csv" | "tsv" | "psv" | "tab";
    Spreadsheet, "Spreadsheet", '■', [18,124,68] => "xlsx" | "xlsm" | "xltx" | "xls" | "ods" | "numbers";
    Document, "Word document", '■', [43,91,168] => "docx" | "docm" | "dotx" | "doc" | "odt" | "ott" | "rtf" | "pages" | "wpd";
    Presentation, "Presentation", '■', [208,71,35] => "pptx" | "pptm" | "ppt" | "odp" | "key";
    Pdf, "PDF document", '■', [217,48,37] => "pdf";
    Book, "E-book", '■', [138,79,192] => "epub" | "mobi" | "azw" | "azw3" | "fb2" | "cbz" | "cbr" | "djvu";
    Image, "Image", '■', [208,59,122] => "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "bmp" | "webp" | "jxl" | "ppm" | "pgm" | "pbm" | "pnm" | "ico" | "cur" | "tif" | "tiff" | "heic" | "heif" | "avif" | "tga" | "psd" | "qoi" | "xcf" | "raw" | "dng";
    Vector, "Vector image", '■', [240,140,0] => "svg" | "svgz" | "eps" | "ai" | "odg" | "emf" | "wmf";
    Archive, "Archive", '■', [141,110,85] => "zip" | "jar" | "war" | "ear" | "apk" | "aar" | "ipa" | "xpi" | "crx" | "vsix" | "whl" | "egg" | "nupkg" | "kmz" | "usdz" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "tbz2" | "zst" | "7z" | "rar" | "tar" | "lz" | "lzma" | "lz4" | "z" | "cpio" | "deb" | "rpm" | "cab" | "snap" | "appimage" | "pkg";
    Binary, "Binary file", '■', [69,80,92] => "exe" | "dll" | "so" | "dylib" | "o" | "a" | "obj" | "lib" | "bin" | "class" | "pyc" | "pyo" | "wasm" | "dat" | "db" | "sqlite" | "sqlite3" | "iso" | "img" | "dmg" | "elf" | "hi" | "dyn_hi" | "dyn_o" | "beam" | "msi" | "sys" | "ko";
    Font, "Font", '■', [156,61,84] => "ttf" | "otf" | "woff" | "woff2" | "eot" | "ttc" | "pfb" | "pfa" | "fon";
    Audio, "Audio", '■', [0,143,134] => "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "flac" | "wav" | "aif" | "aiff" | "mid" | "midi" | "wma" | "ape";
    Video, "Video", '■', [216,44,85] => "mp4" | "mkv" | "mov" | "webm" | "avi" | "wmv" | "m4v" | "mpg" | "mpeg" | "flv" | "ogv" | "3gp" | "ts_video";
}

const BUILD_NAMES: &[&str] = &["rakefile","justfile","jenkinsfile","vagrantfile","procfile","build","workspace","build.bazel","workspace.bazel","meson.build","sconstruct","gemfile","brewfile","podfile","setup.py","build.gradle","settings.gradle"];
const LICENSE_NAMES: &[&str] = &["license","licence","copying","notice","unlicense","copyright"];
const SHELL_RC: &[&str] = &[".bashrc",".bash_profile",".bash_logout",".bash_aliases",".zshrc",".zprofile",".zshenv",".profile",".kshrc",".inputrc"];
const TEXT_NAMES: &[&str] = &["readme","changelog","changes","authors","contributors","todo","news","install","history"];
