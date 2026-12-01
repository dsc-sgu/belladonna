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
                    Qt.callLater(() => window.desktop.command("settings-fns", "settings", {id: window.fnsId}))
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
            } else if (request === "save-fns") {
                window.fnsId = data.connection_id
            } else if (request === "settings-fns") {
                Qt.callLater(() => window.desktop.command("replace-fns-token", "save_connection", {
                    id: window.fnsId, provider: "fns", name: data.name,
                    phone: data.settings.phone, expected_revision: data.config_revision,
                    token: "fixture.eyJzdWIiOnsiaWQiOiJmaXh0dXJlLWFjY291bnQifX0.signature"
                }))
            } else if (request === "replace-fns-token") {
                Qt.callLater(() => Qt.exit(0))
            }
        }
    }

    property string fnsId: ""

    Timer {
        running: true
        interval: 5000
        onTriggered: Qt.exit(1)
    }

    Component.onCompleted: Qt.callLater(() => window.desktop.command("save-fns", "save_connection", {
        provider: "fns", name: "FNS test", phone: "+79990000000"
    }))
}
