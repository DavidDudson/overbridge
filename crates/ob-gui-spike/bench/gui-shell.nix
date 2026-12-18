{ pkgs ? import <nixpkgs> {} }:
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ pkg-config cmake clang mold ];
  buildInputs = with pkgs; [ wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 libxcursor libxrandr libxi alsa-lib openssl zlib ];
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [ wayland libxkbcommon vulkan-loader libxcb libx11 fontconfig freetype ]);
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
}
