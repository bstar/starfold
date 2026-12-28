{
  description = "STAR/FOLD — a stack-based terminal file manager";

  inputs = {
    nixpkgs.url = "nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    staramp-native = {
      url = "github:bstar/staramp/1ae87f444f18bd5158dd1d87e9ed61e64a2abe22";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.flake-utils.follows = "flake-utils";
    };
  };

  outputs = { self, nixpkgs, flake-utils, staramp-native }:
    let
      # Home-manager module, so STAR/FOLD can be installed and configured
      # declaratively the way the rest of a NixOS setup is.
      hmModule = { config, lib, pkgs, ... }:
        let cfg = config.programs.starfold;
        in {
          options.programs.starfold = {
            enable = lib.mkEnableOption "STAR/FOLD terminal file manager";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              description = "The starfold package to use.";
            };
            theme = lib.mkOption {
              type = lib.types.str;
              default = "catppuccin-mocha";
              description = ''
                A built-in theme id, or the id of a file in
                ~/.local/starfold/themes. Ignored when stylix.enable is set.
              '';
            };
            stylix.enable = lib.mkEnableOption ''
              deriving a STAR/FOLD theme from the active Stylix base16 scheme,
              so the window matches the rest of the desktop automatically
            '';
            settings = lib.mkOption {
              type = lib.types.attrs;
              default = { };
              example = { ui.show_hidden = true; ops.trash = "never"; };
              description = ''
                Extra config.toml settings, merged last and table by table, so
                setting one key in [ui] leaves the rest of [ui] alone.
              '';
            };
          };

          config = lib.mkIf cfg.enable (lib.mkMerge [
            {
              home.packages = [ cfg.package ];
              # STAR/FOLD keeps everything under one directory rather than
              # spreading it across the XDG roots, so this is not
              # xdg.configFile.
              home.file.".local/starfold/config.toml".source =
                (pkgs.formats.toml { }).generate "starfold-config.toml" (
                  lib.recursiveUpdate
                    { ui.theme = if cfg.stylix.enable then "stylix" else cfg.theme; }
                    cfg.settings
                );
            }
            (lib.mkIf cfg.stylix.enable {
              home.file.".local/starfold/themes/stylix.toml".text =
                let c = config.lib.stylix.colors;
                in ''
                  # Generated from the active Stylix scheme.
                  [meta]
                  name = "Stylix"
                  id = "stylix"
                  variant = "${config.stylix.polarity}"

                  [base16]
                '' + lib.concatMapStringsSep "\n"
                  (n: ''base${n} = "#${c."base${n}"}"'')
                  [ "00" "01" "02" "03" "04" "05" "06" "07"
                    "08" "09" "0A" "0B" "0C" "0D" "0E" "0F" ]
                  + "\n";
            })
          ]);
        };
    in
    {
      homeManagerModules.starfold = hmModule;
      homeManagerModules.default = hmModule;
      overlays.default = final: prev: {
        starfold = self.packages.${final.stdenv.hostPlatform.system}.default;
      };
    }
    # Explicit rather than eachDefaultSystem, which would also claim systems
    # nobody has built this on. aarch64-darwin only, as in STAR/AMP: nixpkgs
    # 26.11 dropped x86_64-darwin outright, and naming it fails *evaluation*
    # with a release note rather than merely failing to build.
    // flake-utils.lib.eachSystem [
      "x86_64-linux"
      "aarch64-linux"
      "aarch64-darwin"
    ] (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};

        # One version, read rather than repeated. scripts/check-version.sh
        # asserts the copies that cannot be derived (Cargo.lock).
        cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
        terminalLab = import ./nix/terminal-lab.nix { inherit pkgs; source = ./.; };
        alsaPluginDir = if pkgs.stdenv.hostPlatform.isLinux then pkgs.runCommand "star-media-alsa-plugins" {} ''
          mkdir -p $out
          ln -s ${pkgs.pipewire}/lib/alsa-lib/*.so $out/
          ln -s ${pkgs.alsa-plugins}/lib/alsa-lib/*.so $out/
        '' else "";
        # wgpu loads Vulkan/OpenGL at runtime for the GPU interface renderer.
        gpuLibs = pkgsFor: pkgsFor.lib.optionals pkgsFor.stdenv.hostPlatform.isLinux [
          pkgsFor.vulkan-loader pkgsFor.libGL pkgsFor.wayland pkgsFor.libxkbcommon
          pkgsFor.libx11 pkgsFor.libxcursor pkgsFor.libxi pkgsFor.libxrandr
        ];
        graphicsRuntime = pkgsFor: pkgsFor.buildEnv {
          name = "starfold-graphics-runtime";
          paths = gpuLibs pkgsFor ++ [ pkgsFor.mesa ];
          pathsToLink = [ "/lib" "/share/vulkan/icd.d" ];
        };


        # RAR uses bundled UnRAR C++ compiled by unrar_sys. BZip2's
        # libbz2-rs-sys is pure Rust despite its name. No system archive
        # libraries are needed. Native video previews add FFmpeg and
        # CPAL/ALSA; FFmpeg bindings use clang. Large image previews optionally
        # use vipsthumbnail when present on PATH.
        mkStarfold = { pkgsFor ? pkgs, graphical ? false }:
          pkgsFor.rustPlatform.buildRustPackage {
            # unrar_sys compiles the bundled RARLAB C++ engine.
            nativeBuildInputs = [ pkgsFor.stdenv.cc pkgsFor.pkg-config pkgsFor.clang pkgsFor.makeWrapper ];
            nativeCheckInputs = [ pkgsFor._7zz pkgsFor.unar ];
            buildInputs = [ pkgsFor.ffmpeg ] ++ pkgsFor.lib.optional pkgsFor.stdenv.hostPlatform.isLinux pkgsFor.alsa-lib;
            LIBCLANG_PATH = "${pkgsFor.llvmPackages.libclang.lib}/lib";
            BINDGEN_EXTRA_CLANG_ARGS = "-I${pkgsFor.ffmpeg.dev}/include";
            pname = "starfold";
            version = cargoToml.package.version;
            src = ./.;
            cargoBuildFlags = [ "--workspace" ] ++ pkgsFor.lib.optionals graphical [ "--features" "terminal-graphics" ];
            cargoTestFlags = [ "--workspace" ] ++ pkgsFor.lib.optionals graphical [ "--features" "terminal-graphics" ];
            cargoLock.lockFile = ./Cargo.lock;
            # STAR/CORE comes from a git tag rather than from crates.io, and
            # `cargoLock.lockFile` alone cannot fetch it: nix wants a hash for
            # every source it downloads. Two ways to give it one.
            #
            # `outputHashes` is the reproducible one, and it means a new hash
            # to compute and commit on every STAR/CORE tag -- a second place the
            # version lives, which is exactly the kind of copy that goes stale
            # between the bump and the person who notices.
            #
            # This asks nix's builtin `fetchGit` for it instead. The tag is
            # immutable and `Cargo.lock` records the revision it resolved to,
            # so what is fetched is still pinned; what is given up is the
            # fixed-output hash, which means this fetch happens outside the
            # sandbox and a build with no network cannot do it. That is the
            # right trade here: the lockfile is the pin, and a stale hash
            # nobody bumped is a worse failure than a build that needs the
            # network it was already going to use.
            cargoLock.allowBuiltinFetchGit = true;

            # freedesktop assets, which mean nothing on macOS.
            postInstall = ''
              wrapProgram $out/bin/starfold --set STARFOLD_ARCHIVE_7ZZ ${pkgsFor._7zz}/bin/7zz --set STARFOLD_ARCHIVE_UNAR ${pkgsFor.unar}/bin/unar --set STARFOLD_ARCHIVE_LSAR ${pkgsFor.unar}/bin/lsar
              wrapProgram $out/bin/starfold-archive --set STARFOLD_ARCHIVE_7ZZ ${pkgsFor._7zz}/bin/7zz --set STARFOLD_ARCHIVE_UNAR ${pkgsFor.unar}/bin/unar --set STARFOLD_ARCHIVE_LSAR ${pkgsFor.unar}/bin/lsar
              install -Dm644 NOTICE $out/share/doc/starfold/NOTICE
              cp -R documentation $out/share/doc/starfold/
              for media_license in LICENSES/ffmpeg-*.txt LICENSES/Hayro-*.txt LICENSES/Archive-*.txt; do
                install -Dm644 "$media_license" "$out/share/licenses/starfold/$(basename "$media_license")"
              done
              install -Dm644 LICENSES/UnRAR.txt $out/share/licenses/starfold/UnRAR.txt
              install -Dm644 LICENSES/OFL-Liberation.txt $out/share/licenses/starfold/OFL-Liberation.txt
            '' + pkgsFor.lib.optionalString pkgsFor.stdenv.hostPlatform.isLinux ''
              install -Dm644 packaging/starfold.desktop \
                $out/share/applications/starfold.desktop
              install -Dm644 packaging/starfold.png \
                $out/share/icons/hicolor/256x256/apps/starfold.png
              install -Dm644 packaging/starfold.svg \
                $out/share/icons/hicolor/scalable/apps/starfold.svg
            '';

            meta = with pkgsFor.lib; {
              description = "A native desktop file manager in the STAR family";
              homepage = "https://github.com/bstar/starfold";
              license = licenses.mit;
              mainProgram = "starfold";
              platforms = platforms.linux ++ platforms.darwin;
            };
          };
      in
      {
        packages.default = self.packages.${system}.graphical-host;
        packages.starfold = self.packages.${system}.graphical-host;
        # Both local and remote graphical packages are native Rust.
        packages.graphical-host = pkgs.symlinkJoin {
          name = "starfold-graphical-host-${cargoToml.package.version}";
          paths = [ (mkStarfold { graphical = true; }) ];
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postBuild = ''
            wrapProgram $out/bin/starfold \
              --prefix PATH : ${staramp-native.packages.${system}.default}/bin \
              --set ALSA_PLUGIN_DIR "${alsaPluginDir}" \
              ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''--set-default LIBVA_DRIVERS_PATH "${pkgs.mesa}/lib/dri" --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (gpuLibs pkgs)}''}
          '';
        };
        packages.graphical = pkgs.symlinkJoin {
          name = "starfold-graphical-${cargoToml.package.version}";
          paths = [ self.packages.${system}.graphical-host ];
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postBuild = ''
            makeWrapper $out/bin/starfold $out/bin/starfold-graphical \
              --add-flags graphical
          '';
        };

        # buildRustPackage runs `cargo test` as part of building the package,
        # so naming it here makes `nix flake check` cover the test suite too.
        checks = {
          inherit (self.packages.${system}) default;

          fmt = pkgs.runCommand "cargo-fmt"
            { nativeBuildInputs = [ pkgs.rustfmt ]; }
            ''
              cd ${./.}
              find src tests extensions -name '*.rs' -print0 \
                | xargs -0 rustfmt --check --edition 2021
              touch $out
            '';
        };

        formatter = pkgs.nixpkgs-fmt;

        # These displays/emulators are Linux-only; preserve Darwin evaluation.
        packages.${if pkgs.stdenv.hostPlatform.isLinux then "graphics-runtime" else null} = graphicsRuntime pkgs;
        packages.${if pkgs.stdenv.hostPlatform.isLinux then "terminal-lab" else null} = terminalLab.package;
        packages.${if pkgs.stdenv.hostPlatform.isLinux then "terminal-lab-manifest" else null} = terminalLab.manifest;
        devShells.${if pkgs.stdenv.hostPlatform.isLinux then "terminal-lab" else null} = terminalLab.shell;
        apps.${if pkgs.stdenv.hostPlatform.isLinux then "terminal-lab" else null} = flake-utils.lib.mkApp { drv = terminalLab.package; };
        checks.${if pkgs.stdenv.hostPlatform.isLinux then "terminal-lab" else null} = terminalLab.check;

        apps.default = flake-utils.lib.mkApp {
            drv = self.packages.${system}.default;
        };
        apps.graphical = flake-utils.lib.mkApp {
          drv = self.packages.${system}.graphical;
          exePath = "/bin/starfold-graphical";
        };

        devShells.default = pkgs.mkShell {
          STARFOLD_ARCHIVE_7ZZ = "${pkgs._7zz}/bin/7zz";
          STARFOLD_ARCHIVE_LSAR = "${pkgs.unar}/bin/lsar";
          STARFOLD_ARCHIVE_UNAR = "${pkgs.unar}/bin/unar";
          ALSA_PLUGIN_DIR = alsaPluginDir;
          LIBVA_DRIVERS_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "${pkgs.mesa}/lib/dri";
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (gpuLibs pkgs);
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          BINDGEN_EXTRA_CLANG_ARGS = "-I${pkgs.ffmpeg.dev}/include";
          buildInputs = [ pkgs.ffmpeg ] ++ pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux pkgs.alsa-lib;
          packages = (with pkgs; [
            stdenv.cc
            pkg-config
            clang
            ffmpeg
            _7zz
            unar
            rustc
            cargo
            rustfmt
            clippy
            rust-analyzer
            # STAR/CORE is a git dependency, and cargo fetches it with the
            # git on PATH (`CARGO_NET_GIT_FETCH_WITH_CLI=true`, which is what
            # lets an `insteadOf` rewrite to ssh work). On a Mac with Xcode
            # selected, `/usr/bin/git` is a shim that asks xcrun where git
            # is, and inside this shell xcrun is nix's, which answers "tool
            # 'git' not found". Nix's own git, first on PATH, is the fix.
            git
            # scripts/check-version.sh reads `cargo metadata`.
            jq
            # The licence and advisory gate, so it is run before CI runs it.
            # `deny.toml` has one allowed git source, and the check that the
            # list still has exactly what it should is this command.
            cargo-deny
          ]);

          shellHook = ''
            echo "STAR/FOLD devshell · rustc $(rustc --version | cut -d' ' -f2)"
          '';
        };
      });
}
