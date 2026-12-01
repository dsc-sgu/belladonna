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
    property bool sendingApproval: false
    property bool showTechnical: false
    property bool retryApproved: false
    readonly property bool canRetry: operation?.state === "unknown"
        && operation.request?.external_id === null && operation.request?.archive === false
        && !operation.retry_authorized_at && !retryApproved

    function inspect(connectionId) {
        if (sendingApproval)
            return
        requestId = "anytype-delivery-" + (++serial)
        operation = null
        retryApproved = false
        showTechnical = false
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
            if (window.sendingApproval) {
                window.sendingApproval = false
                window.retryApproved = !error
                window.status = error || qsTr("Одна попытка разрешена. Запустите синхронизацию выбранных с включённым Anytype.")
                return
            }
            window.operation = error ? null : data
            window.retryApproved = !!data?.retry_authorized_at
            window.status = error || (!data ? qsTr("Ожидающей операции уже нет.") :
                window.retryApproved ? qsTr("Одна попытка разрешена. Запустите синхронизацию выбранных с включённым Anytype.") : "")
        }
    }

    Pane {
        id: pane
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
            Label {
                Layout.fillWidth: true
                visible: window.canRetry
                text: qsTr("Проверьте, есть ли этот чек в исходном спейсе Anytype. Если его там нет, разрешите одну повторную попытку.")
                wrapMode: Text.Wrap
            }
            RowLayout {
                Button {
                    objectName: "anytypeRetry"
                    text: qsTr("Повторить создание…")
                    visible: window.canRetry
                    enabled: !window.desktop.busy && !window.sendingApproval
                    onClicked: confirmRetry.open()
                }
                Button {
                    visible: !!window.operation
                    text: window.showTechnical ? qsTr("Скрыть запрос и ответ") : qsTr("Показать запрос и ответ")
                    onClicked: window.showTechnical = !window.showTechnical
                }
            }
            ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: !!window.operation && window.showTechnical
                TextArea {
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    text: window.operation ? JSON.stringify(window.operation, null, 2) : ""
                }
            }
            Item { Layout.fillHeight: !window.showTechnical }
        }

        ModalDialog {
            id: confirmRetry
            objectName: "confirmAnytypeRetry"
            width: Math.min(460, pane.width - 24)
            implicitHeight: 210
            title: qsTr("Разрешить повторное создание?")
            standardButtons: Dialog.Yes | Dialog.Cancel
            contentItem: Label {
                text: qsTr("Подтвердите, что проверили исходный спейс и не нашли этот чек. Если первая попытка всё-таки создала объект, повтор может создать дубль.")
                wrapMode: Text.Wrap
            }
            onAccepted: {
                window.requestId = "anytype-retry-" + (++window.serial)
                window.sendingApproval = true
                window.desktop.command(window.requestId, "anytype_authorize_retry",
                    {operation_key: window.operation.operation_key})
            }
        }
    }
}
