%global debug_package %{nil}

# Replaced by scripts/build-srpm.sh. The source tarball keeps the raw Cargo
# version; RPM Version must not contain a hyphen.
%global _auriga_source_version @AURIGA_VERSION@
%global _auriga_rpm_version %(echo %{_auriga_source_version} | tr '-' '.')

Name:           sirius-os-photo
Version:        %{_auriga_rpm_version}
Release:        1%{?dist}
Summary:        Native photo resizing and conversion app for Sirius OS
License:        MIT
URL:            https://github.com/jonathonp3/sirius-os-photo
BuildArch:      x86_64

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  make
BuildRequires:  binutils
BuildRequires:  pkgconf-pkg-config
BuildRequires:  gtk4-devel
BuildRequires:  libadwaita-devel

Requires:       gtk4
Requires:       libadwaita

Source0:        sirius-os-photo-%{_auriga_source_version}.tar.gz
Source1:        sirius-os-photo-%{_auriga_source_version}-vendor.tar.xz

%description
Auriga is the native photo resizing and conversion application for Sirius OS.
It is a GTK4 and libadwaita app with image processing and EXIF support.

This package installs the Auriga binary, desktop entry, SVG and PNG icons,
AppStream metadata, license, and README.

%prep
%setup -q -n sirius-os-photo-%{_auriga_source_version}
tar -xJf %{SOURCE1}
mkdir -p .cargo
cat > .cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
EOF

%build
export CARGO_NET_OFFLINE=true
cargo build --release --locked --offline

%install
install -Dpm0755 target/release/auriga %{buildroot}%{_bindir}/auriga
install -Dpm0644 packaging/org.siriusos.Auriga.desktop \
  %{buildroot}%{_datadir}/applications/org.siriusos.Auriga.desktop
install -Dpm0644 packaging/org.siriusos.Auriga.svg \
  %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/org.siriusos.Auriga.svg
install -Dpm0644 packaging/org.siriusos.Auriga.png \
  %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/org.siriusos.Auriga.png
install -Dpm0644 packaging/org.siriusos.Auriga.metainfo.xml \
  %{buildroot}%{_datadir}/metainfo/org.siriusos.Auriga.metainfo.xml

%post
update-desktop-database -q %{_datadir}/applications 2>/dev/null || :
gtk-update-icon-cache -q %{_datadir}/icons/hicolor 2>/dev/null || :
appstreamcli refresh-cache --force 2>/dev/null || :

%postun
update-desktop-database -q %{_datadir}/applications 2>/dev/null || :
gtk-update-icon-cache -q %{_datadir}/icons/hicolor 2>/dev/null || :
appstreamcli refresh-cache --force 2>/dev/null || :

%files
%{_bindir}/auriga
%{_datadir}/applications/org.siriusos.Auriga.desktop
%{_datadir}/icons/hicolor/scalable/apps/org.siriusos.Auriga.svg
%{_datadir}/icons/hicolor/256x256/apps/org.siriusos.Auriga.png
%{_datadir}/metainfo/org.siriusos.Auriga.metainfo.xml
%license LICENSE
%doc README.md

%changelog
* Fri Jan 02 2027 Jonathon P <jonathon@sirius-os> - 0.3.7-1
- Add a headless MCP stdio server for inspecting image metadata, listing
  supported images, and running Auriga’s crop/resize/rotate/convert/batch
  pipeline with safe output naming.
- Share EXIF orientation/GPS handling and harden unique-name generation
  against existing symlinks.

* Wed Dec 30 2026 Jonathon P <jonathon@sirius-os> - 0.3.5-1
- Add the initial COPR RPM for Wolf-OS.
- Build with vendored Cargo dependencies for offline COPR builds.
