import QtQuick
import QtQuick.Controls

ApplicationWindow {
    id: window
    required property var desktop
    required property var connectionsModel
    required property var expensesModel
    required property string anytypeUrl
    property bool fnsRendered: false
    width: 400
    height: 300
    visible: true

    ListView {
        anchors.fill: parent
        model: window.connectionsModel
        delegate: ItemDelegate {
            required property string name
            text: name
            enabled: !window.desktop.busy
            Component.onCompleted: {
                if (text === "FNS test" && enabled && !window.fnsRendered) {
                    window.fnsRendered = true
                    Qt.callLater(() => window.desktop.command("save-anytype", "save_connection", {
                        provider: "anytype", name: "Anytype test", base_url: window.anytypeUrl,
                        token: "fixture-token", space_id: "test-space", read: true, write: true,
                        mappings: []
                    }))
                } else if (text === "Anytype test" && enabled && window.fnsRendered) {
                    Qt.callLater(() => Qt.exit(0))
                }
            }
        }
    }

    Connections {
        target: window.desktop
        function onReply(request, data, error) {
            if (error) {
                console.error(request, error)
                Qt.callLater(() => Qt.exit(1))
            }
        }
    }

    Timer {
        running: true
        interval: 5000
        onTriggered: Qt.exit(1)
    }

    Component.onCompleted: Qt.callLater(() => window.desktop.command("save-fns", "save_connection", {
        provider: "fns", name: "FNS test", phone: "+79990000000"
    }))
}
