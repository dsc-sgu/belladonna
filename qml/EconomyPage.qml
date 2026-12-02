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
    property bool showPayments: false
    property bool archivedPurchases: false
    property var payments: []
    property var obligations: []
    property string purchaseId: ""
    property string paymentId: ""
    property string obligationId: ""
    property var document: null
    property var selectedItems: []
    property var books: []
    property string recognitionBook: ""
    property var recognitionAccounts: []
    property var settlementPeriods: []
    property var settlementDraft: null
    property var settlementPreview: null
    signal bankEntryRequested(string entryId)
    readonly property var purchase: purchases.find(row => row.id === purchaseId) || null
    readonly property var payment: payments.find(row => row.id === paymentId) || null
    readonly property var obligation: obligations.find(row => row.id === obligationId) || null

    function request(action, args) {
        pending = "economy-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, args)
    }

    function reload() {
        request("economy_state", {archived:archivedPurchases})
    }

    function existingSelection(rows, id) {
        return rows.some(row => row.id === id) ? id : (rows[0] ? rows[0].id : "")
    }

    function openDocument(value) {
        document = value
        selectedItems = []
    }

    function openPayment(id) {
        if (paymentId !== id) {
            paymentId = id
            resetSettlement()
            repayment.clear()
        }
        paymentCard.open()
    }

    function money(amount, currency) {
        return qsTr("%1 %2").arg((amount / 100).toLocaleString(Qt.locale(), 'f', 2))
            .arg(currency === "RUB" ? "₽" : currency)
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
            purchase: purchase.id, expected_revision: String(purchase.revision), evidence: evidence
        })
    }

    function previewSettlement(amount) {
        if (!payment || !obligation)
            return
        settlementDraft = null
        settlementPreview = null
        request("economy_preview", {
            payment:payment.id, payment_revision:String(payment.revision),
            obligation:obligation.id, obligation_revision:String(obligation.revision),
            amount_minor:amount, book:recognitionBook, account:recognitionChoice.currentValue || ""
        })
    }

    function resetSettlement() {
        settlementPeriods = []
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
                if (data && data.period_ids)
                    page.settlementPeriods = data.period_ids
                return
            }
            if (request.endsWith("-economy_state")) {
                page.purchases = data.purchases
                page.payments = data.payments
                page.obligations = data.obligations
                page.books = data.books || []
                page.purchaseId = page.existingSelection(page.purchases, page.purchaseId)
                page.paymentId = page.existingSelection(page.payments, page.paymentId)
                page.obligationId = page.existingSelection(page.obligations, page.obligationId)
            } else if (request.endsWith("-economy_accounts")) {
                page.recognitionAccounts = data
            } else if (request.endsWith("-economy_reopen")) {
                page.previewSettlement(repayment.text)
            } else if (request.endsWith("-economy_preview")) {
                page.settlementPreview = data
                page.settlementDraft = data.draft
                page.settlementPeriods = data.closed_period_ids || []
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
                visible: page.showPayments
                TabButton { text: qsTr("Все оплаты") }
                TabButton { text: qsTr("Авансы") }
            }
            Button { text: qsTr("Обновить"); enabled: !page.pending; onClicked: page.reload() }
        }

        StackLayout {
            currentIndex: page.showPayments ? sections.currentIndex + 1 : 0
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
                    Button {
                        text: qsTr("Сведения")
                        enabled: !!page.purchase && !page.pending
                        onClicked: purchaseReview.start(page.purchaseId, page.document)
                    }
                    CheckBox {
                        text: qsTr("Архив")
                        enabled: !page.pending
                        checked: page.archivedPurchases
                        onToggled: {
                            page.archivedPurchases = checked
                            page.reload()
                        }
                    }
                    Button { text: qsTr("Новая покупка"); visible: !page.archivedPurchases; onClicked: addPurchase.open() }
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
                    enabled: !!page.purchase && !page.archivedPurchases && !page.pending
                    onClicked: page.linkEvidence()
                }
            }

            ColumnLayout {
                RowLayout {
                    Item { Layout.fillWidth: true }
                    Button {
                        text: qsTr("Новый платёж")
                        enabled: !page.pending
                        onClicked: paymentFunding.start("")
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Label { text: qsTr("Дата"); Layout.preferredWidth: 105 }
                    Label { text: qsTr("Источник"); Layout.fillWidth: true }
                    Label { text: qsTr("Сумма"); Layout.preferredWidth: 130 }
                    Label { text: qsTr("К назначению"); Layout.preferredWidth: 130 }
                }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ListView {
                        model: page.payments
                        delegate: ItemDelegate {
                            id: paymentRow
                            required property var modelData
                            objectName: "economyPayment-" + modelData.id
                            width: ListView.view.width
                            highlighted: modelData.id === page.paymentId
                            enabled: !page.pending
                            onClicked: page.openPayment(modelData.id)
                            contentItem: RowLayout {
                                Label { text: paymentRow.modelData.paid_on; Layout.preferredWidth: 105 }
                                Label {
                                    text: paymentRow.modelData.bank_entry_id ? qsTr("Выписка") : qsTr("Ручной ввод")
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                }
                                Label {
                                    text: page.money(paymentRow.modelData.amount_minor, paymentRow.modelData.currency_code)
                                    Layout.preferredWidth: 130
                                }
                                Label {
                                    text: page.money(paymentRow.modelData.remaining_minor, paymentRow.modelData.currency_code)
                                    Layout.preferredWidth: 130
                                }
                            }
                        }
                    }
                }
            }
            AdvancePanel { desktop: page.desktop }

        }

        Label { visible: !paymentCard.visible && text.length > 0; text: page.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }

    ModalDialog {
        id: paymentCard
        objectName: "economyPaymentCard"
        property bool distributing: false
        width: Math.min(700, page.width - 24)
        height: Math.min(510, page.height - 24)
        title: qsTr("Платёж")
        standardButtons: Dialog.Close
        onClosed: distributing = false
        contentItem: ScrollView {
            ColumnLayout {
                width: paymentCard.availableWidth
                Label {
                    visible: !!page.payment
                    text: page.payment ? qsTr("%1 · %2 · %3")
                        .arg(page.payment.paid_on)
                        .arg(page.payment.direction === "incoming" ? qsTr("Поступление") : qsTr("Списание"))
                        .arg(page.money(page.payment.amount_minor, page.payment.currency_code)) : ""
                }
                Label {
                    visible: !!page.payment
                    text: page.payment ? qsTr("К назначению: %1")
                        .arg(page.money(page.payment.remaining_minor, page.payment.currency_code)) : ""
                }
                RowLayout {
                    Button {
                        objectName: "economyDistribute"
                        text: qsTr("Распределить остаток")
                        visible: !paymentCard.distributing
                        enabled: page.payment?.remaining_minor > 0 && !page.pending
                        onClicked: paymentCard.distributing = true
                    }
                    Button {
                        objectName: "economyPaymentFunding"
                        text: qsTr("Источник средств")
                        visible: !!page.payment && !page.payment.bank_entry_id
                        enabled: !page.pending
                        onClicked: {
                            paymentCard.close()
                            paymentFunding.start(page.paymentId)
                        }
                    }
                    Button {
                        objectName: "economyBankEntry"
                        text: qsTr("Открыть строку выписки")
                        visible: !!page.payment?.bank_entry_id
                        onClicked: {
                            paymentCard.close()
                            page.bankEntryRequested(page.payment.bank_entry_id)
                        }
                    }
                }
                ColumnLayout {
                    objectName: "economySettlementForm"
                    visible: paymentCard.distributing
                    Layout.fillWidth: true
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
                        ComboBox {
                            Layout.fillWidth: true
                            model: [{id:"", name:qsTr("Учесть только погашение")}].concat(page.books)
                            textRole: "name"
                            valueRole: "id"
                            enabled: !page.pending
                            onActivated: {
                                page.recognitionBook = currentValue
                                page.recognitionAccounts = []
                                page.resetSettlement()
                                if (currentValue)
                                    page.request("economy_accounts", {book:currentValue})
                            }
                            Accessible.name: qsTr("Книга для признания")
                        }
                        ComboBox {
                            id: recognitionChoice
                            Layout.fillWidth: true
                            visible: !!page.recognitionBook
                            enabled: !page.pending
                            model: page.recognitionAccounts.filter(row => row.accounting_start_date)
                            textRole: "name"
                            valueRole: "id"
                            onActivated: page.resetSettlement()
                            Accessible.name: qsTr("Счёт признания")
                        }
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
                            enabled: !!page.settlementDraft && !page.pending && page.settlementPeriods.length === 0
                            onClicked: page.confirmSettlement()
                        }
                    }
                    Label {
                        visible: !!page.settlementPreview
                        text: page.settlementPreview ? qsTr("Остаток платежа после погашения: %1 коп.").arg(page.settlementPreview.remaining_payment_minor) : ""
                    }
                    Repeater {
                        model: page.settlementPreview ? page.settlementPreview.obligations || [] : []
                        Label {
                            required property var modelData
                            text: qsTr("Остаток обязательства после погашения: %1 коп.").arg(modelData.remaining_minor)
                        }
                    }
                    Repeater {
                        model: page.settlementPeriods
                        Button {
                            required property string modelData
                            text: qsTr("Переоткрыть период %1").arg(modelData)
                            enabled: !page.pending
                            onClicked: page.request("economy_reopen", {book:page.recognitionBook, period:modelData})
                        }
                    }
                }
                Label {
                    visible: text.length > 0
                    text: page.notice
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                }
            }
        }
    }

    PaymentFundingDialog {
        id: paymentFunding
        desktop: page.desktop
        hostWidth: page.width
        onChanged: id => {
            page.paymentId = id
            page.resetSettlement()
            page.reload()
        }
    }

    PurchaseReviewDialog {
        id: purchaseReview
        desktop: page.desktop
        hostWidth: page.width
        onChanged: id => {
            page.purchaseId = id
            page.reload()
        }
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
