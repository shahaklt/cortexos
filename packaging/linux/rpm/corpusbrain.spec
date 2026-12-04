Name:           corpusbrain
Version:        %{corpusbrain_version}
Release:        1%{?dist}
Summary:        Local-first desktop record and activity explorer
License:        LicenseRef-Corpusbrain AND CC-BY-SA-4.0 AND CC-BY-SA-2.1-JP AND MIT
Source0:        corpusbrain-staged.tar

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
%{_bindir}/corpusbrain
%{_bindir}/corpusbrain-desktop
/usr/lib/corpusbrain/
%{_datadir}/applications/corpusbrain.desktop
%{_datadir}/icons/hicolor/scalable/apps/corpusbrain.svg
%{_datadir}/corpusbrain/
/usr/lib/systemd/user/corpusbrain-maintenance.service
/usr/lib/systemd/user/corpusbrain-maintenance.timer
%dir %{_docdir}/corpusbrain
%doc %{_docdir}/corpusbrain/atlas.md
%license %{_docdir}/corpusbrain/Z-Anatomy-LICENSE.txt
%license %{_docdir}/corpusbrain/CodeMirror-LICENSES.txt
