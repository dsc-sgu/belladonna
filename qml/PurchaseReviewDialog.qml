import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ModalDialog {
    id: dialog
    required property var desktop
    required property real hostWidth
    property string purchaseId: ""
    property var document: null
    property var purchase: null
    property var candidates: []
    property var counterparties: []
    property string pending: ""
    property string notice: ""
    property int serial: 0
    signal changed(string id)

    width: Math.min(570, hostWidth - 24)
    title: purchase ? purchase.title : qsTr("Покупка")
    standardButtons: Dialog.Close

    function start(id, evidenceDocument) {
        purchaseId = id
        document = evidenceDocument
        purchase = null
        candidates = []
        counterparties = []
        open()
        request("economy_purchase_review", {})
    }

    function request(action, args) {
        pending = "purchase-review-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, Object.assign({
            purchase:purchaseId, revision:purchase ? String(purchase.revision) : ""
        }, args))
    }

    Connections {
        target: dialog.desktop
        function onReply(request, value, error) {
            if (request !== dialog.pending)
                return
            dialog.pending = ""
            if (error) {
                dialog.notice = error
                return
            }
            if (request.endsWith("-economy_purchase_review")) {
                dialog.purchase = value.purchase
                dialog.candidates = value.candidates
                dialog.counterparties = value.counterparties
                labels.text = (value.purchase.annotations || []).join("\n")
            } else {
                dialog.changed(value.id)
                if (value.archived)
                    dialog.close()
                else
                    dialog.request("economy_purchase_review", {})
            }
        }
    }

    contentItem: ColumnLayout {
        Label { text: qsTr("Аналитические метки") }
        TextArea {
            id: labels
            Layout.fillWidth: true
            placeholderText: qsTr("Одна метка на строку")
            readOnly: !dialog.purchase || !!dialog.purchase.archived_at
        }
        Button {
            text: qsTr("Сохранить метки")
            enabled: !!dialog.purchase && !dialog.purchase.archived_at && !dialog.pending
            onClicked: dialog.request("economy_purchase_annotate", {labels:labels.text})
        }
        RowLayout {
            visible: dialog.candidates.length > 0
            ComboBox {
                id: duplicate
                Layout.fillWidth: true
                model: dialog.candidates.map(row => ({id:row.id,
                    title:qsTr("%1 · %2 · %3 коп.").arg(row.title).arg(row.acquired_on).arg(row.amount_minor)}))
                textRole: "title"
                valueRole: "id"
                Accessible.name: qsTr("Возможный дубль")
            }
            Button {
                text: qsTr("Подтвердить тождество")
                enabled: !!duplicate.currentValue && !dialog.pending
                onClicked: {
                    const row = dialog.candidates[duplicate.currentIndex]
                    dialog.request("economy_purchase_merge", {alias:row.id, alias_revision:String(row.revision)})
                }
            }
        }
        RowLayout {
            visible: !!dialog.document && !!dialog.document.receipt.store_id && !!dialog.purchase
            ComboBox {
                id: party
                Layout.fillWidth: true
                model: dialog.counterparties
                textRole: "name"
                valueRole: "id"
                Accessible.name: qsTr("Контрагент торговой точки")
            }
            Button {
                text: qsTr("Подтвердить продавца чека")
                enabled: !!party.currentValue && !dialog.pending
                onClicked: dialog.request("economy_purchase_shop", {receipt:dialog.document.receipt.id, counterparty:party.currentValue})
            }
        }
        Button {
            text: qsTr("Архивировать покупку")
            enabled: !!dialog.purchase && !dialog.purchase.archived_at && !dialog.pending
            onClicked: dialog.request("economy_purchase_archive", {})
        }
        Label { visible: !!dialog.notice; text: dialog.notice; Layout.fillWidth: true; wrapMode: Text.Wrap }
    }
}
