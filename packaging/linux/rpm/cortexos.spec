Name:           cortexos
Version:        %{cortexos_version}
Release:        1%{?dist}
Summary:        Local-first desktop record and activity explorer
License:        LicenseRef-CortexOS AND CC-BY-SA-4.0 AND CC-BY-SA-2.1-JP AND MIT
Source0:        cortexos-staged.tar

# Qt loads these modules at runtime, so ELF dependency scanning alone is insufficient.
Requires:       qt6-qtbase
Requires:       qt6-qtdeclarative
Requires:       qt6-qtwebchannel
Requires:       qt6-qtwebengine
Requires:       util-linux
Recommends:     git
Recommends:     tesseract
Recommends:     qt6-qtwayland

%description
Organize authored notes and opted-in activity in a local record and explore
them through an anatomical graph, timeline and query tools.

%install
mkdir -p "%{buildroot}"
tar -xf "%{SOURCE0}" -C "%{buildroot}"

%files
%{_bindir}/cortexos
%{_bindir}/cortexos-desktop
/usr/lib/cortexos/
%{_datadir}/applications/cortexos.desktop
%{_datadir}/icons/hicolor/scalable/apps/cortexos.svg
%{_datadir}/cortexos/
/usr/lib/systemd/user/cortexos-maintenance.service
/usr/lib/systemd/user/cortexos-maintenance.timer
%dir %{_docdir}/cortexos
%doc %{_docdir}/cortexos/atlas.md
%license %{_docdir}/cortexos/Z-Anatomy-LICENSE.txt
%license %{_docdir}/cortexos/CodeMirror-LICENSES.txt
