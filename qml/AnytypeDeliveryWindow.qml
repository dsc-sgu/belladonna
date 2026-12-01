import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Window {
    id: window
    title: qsTr("Отправка в Anytype")
    flags: Qt.Dialog | Qt.WindowTitleHint | Qt.WindowCloseButtonHint
    modality: Qt.NonModal
    width: 740
    height: 520
    minimumWidth: 420
    minimumHeight: 300

    required property var desktop
    property int serial: 0
    property string requestId: ""
    property var operation: null
    property string status: ""

    function inspect(connectionId) {
        requestId = "anytype-delivery-" + (++serial)
        operation = null
        status = qsTr("Читаем журнал отправки…")
        show()
        requestActivate()
        desktop.command(requestId, "anytype_delivery_details", {id: connectionId})
    }

    Connections {
        target: window.desktop
        function onReply(request, data, error) {
            if (request !== window.requestId)
                return
            window.operation = error ? null : data
            window.status = error || (data ? "" : qsTr("Ожидающей операции уже нет."))
        }
    }

    Pane {
        anchors.fill: parent
        ColumnLayout {
            anchors.fill: parent
            Label {
                Layout.fillWidth: true
                visible: window.status !== ""
                text: window.status
                wrapMode: Text.Wrap
            }
            Label {
                Layout.fillWidth: true
                visible: !!window.operation?.receipt
                text: {
                    const receipt = window.operation?.receipt
                    if (!receipt)
                        return ""
                    return qsTr("%1 · %2 · %3 ₽ · ФД %4")
                        .arg(receipt.seller || qsTr("Чек"))
                        .arg(receipt.date.substring(0, 10))
                        .arg(Number(receipt.total_cents / 100).toLocaleString(Qt.locale(), "f", 2))
                        .arg(receipt.document || "—")
                }
                wrapMode: Text.Wrap
            }
            Label {
                Layout.fillWidth: true
                visible: !!window.operation
                text: window.operation?.diagnostic?.reason || qsTr("HTTP-ответ для этой операции не был сохранён.")
                wrapMode: Text.Wrap
            }
            ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: !!window.operation
                TextArea {
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    text: window.operation ? JSON.stringify(window.operation, null, 2) : ""
                }
            }
        }
    }
}
