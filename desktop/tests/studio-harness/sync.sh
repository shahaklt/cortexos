#!/bin/sh
# Copies the desktop QML into run/ with the mock backend hooks, runs the harness offscreen.
cd /private/tmp/claude-501/s/051002215701/scratchpad/qtest
rm -rf run/studio; cp -r ../cortexos/desktop/studio run/studio
python3 - <<'PY'
s=open('../cortexos/desktop/CortexStudio.qml').read()
s=s.replace("    property var snap: null","    property var recordBackend: null\n    popupType: Popup.Item\n    closePolicy: Popup.NoAutoClose\n    property var snap: null",1)
open('run/CortexStudio.qml','w').write(s)
PY
rm -f out_*.png
cd run
export QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QML_XHR_ALLOW_FILE_READ=1 QT_QUICK_CONTROLS_STYLE=Fusion
timeout 90 ../../qt/6.8.3/macos/bin/qml harness.qml 2>&1 | grep -v 'OpenGLContext\|fonts' | head -40
ls ../out_*.png 2>/dev/null
