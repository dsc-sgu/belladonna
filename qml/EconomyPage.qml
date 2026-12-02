import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: page
    required property var desktop
    property int serial: 0
    property string pending: ""
    property string notice: ""
    property var purchases: []
    property var payments: []
    property var obligations: []
    property string purchaseId: ""
    property string paymentId: ""
    property string obligationId: ""
    property var document: null
    property var selectedItems: []
    property var settlementDraft: null
    property var settlementPreview: null
    readonly property var purchase: purchases.find(row => row.id === purchaseId) || null
    readonly property var payment: payments.find(row => row.id === paymentId) || null
    readonly property var obligation: obligations.find(row => row.id === obligationId) || null

    function request(action, args) {
        pending = "economy-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, args)
    }

    function reload() {
        request("economy_state", {})
    }

    function existingSelection(rows, id) {
        return rows.some(row => row.id === id) ? id : (rows[0] ? rows[0].id : "")
    }

    function openDocument(value) {
        document = value
        selectedItems = []
        sections.currentIndex = 0
    }

    function toggleItem(id, selected) {
        selectedItems = selected
            ? selectedItems.concat([id]) : selectedItems.filter(item => item !== id)
    }

    function linkEvidence() {
        if (!purchase || !document)
            return
        const evidence = selectedItems.length
            ? selectedItems.map(id => ({kind:"receipt_item", id:id}))
            : [{kind:"receipt", id:document.receipt.id}]
        request("economy_link_evidence", {
            purchase: purchase.id, expected_revision: purchase.revision, evidence: evidence
        })
    }

    function previewSettlement(amount) {
        if (!payment || !obligation)
            return
        settlementDraft = null
        settlementPreview = null
        request("economy_preview", {
            payment:payment.id, payment_revision:payment.revision,
            obligation:obligation.id, obligation_revision:obligation.revision,
            amount_minor:amount
        })
    }

    function resetSettlement() {
        settlementDraft = null
        settlementPreview = null
    }

    function confirmSettlement() {
        if (settlementDraft && settlementPreview.payment_id === paymentId)
            request("economy_confirm", {payment:settlementPreview.payment_id, draft:settlementDraft})
    }

    Component.onCompleted: reload()

    Connections {
        target: page.desktop
        function onReply(request, data, error) {
            if (request !== page.pending)
                return
            page.pending = ""
            if (error) {
                page.notice = error
                return
            }
            if (request.endsWith("-economy_state")) {
                page.purchases = data.purchases
                page.payments = data.payments
                page.obligations = data.obligations
                page.purchaseId = page.existingSelection(page.purchases, page.purchaseId)
                page.paymentId = page.existingSelection(page.payments, page.paymentId)
                page.obligationId = page.existingSelection(page.obligations, page.obligationId)
            } else if (request.endsWith("-economy_preview")) {
                page.settlementPreview = data
                page.settlementDraft = data.draft
            } else if (request.endsWith("-economy_confirm")) {
                page.resetSettlement()
                page.reload()
            } else if (request.endsWith("-economy_record_purchase") || request.endsWith("-economy_link_evidence")) {
                page.purchaseId = data.id
                page.selectedItems = []
                page.reload()
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12

        RowLayout {
            Layout.fillWidth: true
            TabBar {
                id: sections
                Layout.fillWidth: true
                TabButton { text: qsTr("Покупки") }
                TabButton { text: qsTr("Погашение") }
            }
            Button { text: qsTr("Обновить"); enabled: !page.pending; onClicked: page.reload() }
        }

        StackLayout {
            currentIndex: sections.currentIndex
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                RowLayout {
                    ComboBox {
                        id: purchaseChoice
                        Layout.fillWidth: true
                        model: page.purchases
                        textRole: "title"
                        valueRole: "id"
                        currentIndex: page.purchases.findIndex(row => row.id === page.purchaseId)
                        onActivated: page.purchaseId = currentValue
                        Accessible.name: qsTr("Покупка")
                    }
                    Button { text: qsTr("Новая покупка"); onClicked: addPurchase.open() }
                }
                Label {
                    visible: !!page.purchase
                    text: page.purchase ? qsTr("Связанных документов и позиций: %1").arg(page.purchase.evidence.length) : ""
                    Layout.fillWidth: true
                }
                Label {
                    visible: !!page.document
                    text: qsTr("Выберите позиции или свяжите чек целиком")
                    Layout.fillWidth: true
                }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ListView {
                        model: page.document ? page.document.items : []
                        delegate: CheckDelegate {
                            required property var modelData
                            width: ListView.view.width
                            text: modelData.title
                            checked: page.selectedItems.includes(modelData.id)
                            onToggled: page.toggleItem(modelData.id, checked)
                        }
                    }
                }
                Button {
                    text: page.selectedItems.length ? qsTr("Связать выбранные позиции") : qsTr("Связать чек целиком")
                    visible: !!page.document
                    enabled: !!page.purchase && !page.pending
                    onClicked: page.linkEvidence()
                }
            }

            ColumnLayout {
                Label { text: qsTr("Платёж") }
                ComboBox {
                    Layout.fillWidth: true
                    model: page.payments.map(row => ({id:row.id, label:qsTr("%1 · остаток %2 коп.").arg(row.paid_on).arg(row.remaining_minor)}))
                    textRole: "label"
                    enabled: !page.pending
                    valueRole: "id"
                    currentIndex: page.payments.findIndex(row => row.id === page.paymentId)
                    onActivated: { page.paymentId = currentValue; page.resetSettlement() }
                    Accessible.name: qsTr("Платёж")
                }
                Label { text: qsTr("Обязательство") }
                ComboBox {
                    Layout.fillWidth: true
                    model: page.obligations.map(row => ({id:row.id, label:qsTr("%1 · остаток %2 коп.").arg(row.counterparty_id || row.id).arg(row.remaining_minor)}))
                    textRole: "label"
                    enabled: !page.pending
                    valueRole: "id"
                    currentIndex: page.obligations.findIndex(row => row.id === page.obligationId)
                    onActivated: { page.obligationId = currentValue; page.resetSettlement() }
                    Accessible.name: qsTr("Обязательство")
                }
                RowLayout {
                    TextField {
                        id: repayment
                        placeholderText: qsTr("Сумма в копейках")
                        inputMethodHints: Qt.ImhDigitsOnly
                        Layout.fillWidth: true
                        onTextEdited: page.resetSettlement()
                    }
                    Button {
                        text: qsTr("Предпросмотр")
                        enabled: !!page.payment && !!page.obligation && repayment.text.length > 0 && !page.pending
                        onClicked: page.previewSettlement(repayment.text)
                    }
                    Button {
                        text: qsTr("Подтвердить")
                        enabled: !!page.settlementDraft && !page.pending
                        onClicked: page.confirmSettlement()
                    }
                }
                Label {
                    visible: !!page.settlementPreview
                    text: page.settlementPreview ? qsTr("Остаток платежа после погашения: %1 коп.").arg(page.settlementPreview.remaining_payment_minor) : ""
                }
                Item { Layout.fillHeight: true }
            }
        }

        Label { visible: text.length > 0; text: page.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }

    ModalDialog {
        id: addPurchase
        width: Math.min(450, page.width - 24)
        title: qsTr("Новая покупка")
        standardButtons: Dialog.Save | Dialog.Cancel
        onAccepted: page.request("economy_record_purchase", {
            title:purchaseTitle.text, acquired_on:purchaseDate.text, amount_minor:purchaseTotal.text
        })
        contentItem: ColumnLayout {
            TextField { id: purchaseTitle; placeholderText: qsTr("Название"); Layout.fillWidth: true }
            TextField { id: purchaseDate; placeholderText: qsTr("Дата, ГГГГ-ММ-ДД"); Layout.fillWidth: true }
            TextField { id: purchaseTotal; placeholderText: qsTr("Сумма в копейках"); inputMethodHints: Qt.ImhDigitsOnly; Layout.fillWidth: true }
        }
    }
}
