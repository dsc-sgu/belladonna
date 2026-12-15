import QtQuick
import QtQuick.Controls

ApplicationWindow {
    id: window
    required property var dashboard
    title: qsTr("Белладонна — покупки")
    visible: true
    width: 820
    height: 560
    minimumWidth: 510
    minimumHeight: 360

    SpendingReport {
        anchors.fill: parent
        anchors.margins: 20
        dashboard: window.dashboard
    }
}
