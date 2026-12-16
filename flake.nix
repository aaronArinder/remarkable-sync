{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
  outputs = { nixpkgs, ... }:
    let each = nixpkgs.lib.genAttrs [ "x86_64-darwin" "aarch64-darwin" "x86_64-linux" ];
    in {
      packages = each (s: let p = nixpkgs.legacyPackages.${s}; in {
        default = p.rustPlatform.buildRustPackage {
          pname = "remarkable-sync";
          version = "0.1.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = [ p.makeWrapper ];
          nativeCheckInputs = [ p.poppler-utils p.typst p.git ];
          postInstall = ''
            wrapProgram $out/bin/remarkable-sync \
              --prefix PATH : ${p.lib.makeBinPath [ p.poppler-utils p.typst ]} \
              --set FONTCONFIG_FILE ${p.makeFontsConf { fontDirectories = [ p.liberation_ttf p.dejavu_fonts ]; }}
          '';
        };
      });
      devShells = each (s: let p = nixpkgs.legacyPackages.${s}; in {
        default = p.mkShell {
          packages = [ p.cargo p.rustc p.poppler-utils p.typst ];
          # Substitutes for fonts a PDF does not embed.
          FONTCONFIG_FILE = p.makeFontsConf { fontDirectories = [ p.liberation_ttf p.dejavu_fonts ]; };
        };
      });
    };
}
