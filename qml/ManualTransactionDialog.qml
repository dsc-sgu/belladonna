import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ModalDialog {
    id: editor
    required property var desktop
    required property string bookId
    required property var accounts
    required property var journal
    required property real hostWidth
    required property real hostHeight
    property string rootId: ""
    property var history: []
    property var preview: null
    property string preparedDraft: ""
    property var closedPeriods: []
    property var previewInput: null
    property string pending: ""
    property string notice: ""
    property int serial: 0
    readonly property var activeAccounts: accounts.filter(row => !row.archived_at && row.accounting_start_date)
    readonly property var currentVersion: history.length ? history[history.length - 1] : null
    readonly property var currentTransaction: currentVersion && currentVersion.transaction_id
        ? journal.find(row => row.id === currentVersion.transaction_id) : null
    signal changed()

    width: Math.min(700, hostWidth - 24)
    height: Math.min(570, hostHeight - 24)
    title: rootId ? qsTr("История ручной транзакции") : qsTr("Ручная транзакция")
    standardButtons: Dialog.Close

    function start(row) {
        rootId = row ? row.manual_root_id || row.id : ""
        history = []
        clearPreview()
        postingLines.clear()
        changeType.currentIndex = 0
        accountingDate.text = row ? row.accounting_date : Qt.formatDate(new Date(), "yyyy-MM-dd")
        description.text = row ? row.description : ""
        reason.clear()
        notice = ""
        open()
        if (rootId)
            request("ledger_manual_history", {})
    }

    function request(action, args) {
        pending = "manual-journal-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, Object.assign({book:bookId, transaction:rootId}, args))
    }

    function clearPreview() {
        preview = null
        preparedDraft = ""
        closedPeriods = []
        previewInput = null
    }

    function previewChange(args) {
        if (!currentVersion)
            return
        clearPreview()
        previewInput = Object.assign({expected_revision:String(currentVersion.revision)}, args)
        request("ledger_manual_preview", previewInput)
    }

    function serializeLines() {
        const rows = []
        for (let index = 0; index < postingLines.count; ++index) {
            const row = postingLines.get(index)
            rows.push({account_id:row.account_id, side:row.side, amount_minor:row.amount_minor})
        }
        return rows
    }

    function loadCurrent() {
        postingLines.clear()
        if (!currentTransaction)
            return
        for (const posting of currentTransaction.postings)
            postingLines.append({account_id:posting.account_id, side:posting.side, amount_minor:String(posting.amount_minor)})
    }

    ListModel { id: postingLines }

    Connections {
        target: editor.desktop
        function onReply(request, data, error) {
            if (request !== editor.pending)
                return
            editor.pending = ""
            if (error) {
                editor.notice = error
                editor.closedPeriods = data && data.period_ids ? data.period_ids : []
                return
            }
            if (request.endsWith("-ledger_manual_history")) {
                editor.history = data
                editor.loadCurrent()
            } else if (request.endsWith("-ledger_manual_preview")) {
                editor.preview = data.preview
                editor.preparedDraft = data.draft
                editor.closedPeriods = data.preview.closed_period_ids
            } else if (request.endsWith("-ledger_manual_reopen")) {
                if (editor.previewInput)
                    editor.request("ledger_manual_preview", editor.previewInput)
            } else {
                editor.changed()
                editor.close()
            }
        }
    }

    contentItem: ColumnLayout {
        ScrollView {
            enabled: !editor.pending
            Layout.fillWidth: true
            Layout.fillHeight: true
            ColumnLayout {
                width: editor.availableWidth
                Repeater {
                    model: editor.history
                    Label {
                        required property var modelData
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: qsTr("Версия %1 · %2").arg(modelData.revision)
                            .arg(modelData.reason || qsTr("исходная запись"))
                    }
                }
                ComboBox {
                    id: changeType
                    visible: !!editor.rootId && !!editor.currentTransaction
                    model: [{id:"amend", title:qsTr("Исправить")}, {id:"cancel", title:qsTr("Аннулировать")}]
                    textRole: "title"
                    valueRole: "id"
                    onActivated: editor.clearPreview()
                }
                TextField {
                    id: accountingDate
                    visible: !editor.rootId || !!editor.currentTransaction
                    placeholderText: qsTr("Дата, ГГГГ-ММ-ДД")
                    Layout.fillWidth: true
                    onTextEdited: editor.clearPreview()
                }
                TextField {
                    id: description
                    visible: !editor.rootId || (!!editor.currentTransaction && changeType.currentValue !== "cancel")
                    placeholderText: qsTr("Описание")
                    Layout.fillWidth: true
                    onTextEdited: editor.clearPreview()
                }
                TextField {
                    id: reason
                    visible: !!editor.rootId && !!editor.currentTransaction
                    placeholderText: qsTr("Причина исправления или аннулирования")
                    Layout.fillWidth: true
                    onTextEdited: editor.clearPreview()
                }
                ColumnLayout {
                    visible: description.visible
                    Layout.fillWidth: true
                    Repeater {
                        model: postingLines
                        RowLayout {
                            id: posting
                            required property int index
                            required property string account_id
                            required property string side
                            required property string amount_minor
                            ComboBox {
                                Layout.fillWidth: true
                                model: editor.activeAccounts
                                textRole: "name"
                                valueRole: "id"
                                currentIndex: editor.activeAccounts.findIndex(account => account.id === posting.account_id)
                                onActivated: {
                                    editor.clearPreview()
                                    postingLines.setProperty(posting.index, "account_id", currentValue)
                                }
                                Accessible.name: qsTr("Счёт проводки")
                            }
                            ComboBox {
                                model: [{id:"debit",title:qsTr("Дебет")},{id:"credit",title:qsTr("Кредит")}]
                                textRole: "title"
                                valueRole: "id"
                                currentIndex: posting.side === "debit" ? 0 : 1
                                onActivated: {
                                    editor.clearPreview()
                                    postingLines.setProperty(posting.index, "side", currentValue)
                                }
                                Accessible.name: qsTr("Сторона проводки")
                            }
                            TextField {
                                text: posting.amount_minor
                                placeholderText: qsTr("Копейки")
                                inputMethodHints: Qt.ImhDigitsOnly
                                onTextEdited: {
                                    editor.clearPreview()
                                    postingLines.setProperty(posting.index, "amount_minor", text)
                                }
                            }
                            Button {
                                text: qsTr("Убрать")
                                onClicked: {
                                    editor.clearPreview()
                                    postingLines.remove(posting.index)
                                }
                            }
                        }
                    }
                    Button {
                        text: qsTr("Добавить проводку")
                        enabled: editor.activeAccounts.length > 0
                        onClicked: {
                            editor.clearPreview()
                            postingLines.append({account_id:editor.activeAccounts[0].id, side:"debit", amount_minor:""})
                        }
                    }
                }
                Label {
                    visible: !!editor.preview
                    text: editor.preview ? qsTr("Встречная запись на %1").arg(editor.preview.reversal_date) : ""
                    font.bold: true
                }
                Repeater {
                    model: editor.preview ? editor.preview.reversal_postings : []
                    Label {
                        required property var modelData
                        readonly property var account: editor.accounts.find(row => row.id === modelData.account_id)
                        text: qsTr("%1 · %2 · %3 коп.")
                            .arg(modelData.side === "debit" ? qsTr("Дебет") : qsTr("Кредит"))
                            .arg(account ? account.name : modelData.account_id).arg(modelData.amount_minor)
                    }
                }
            }
        }
        RowLayout {
            Button {
                text: qsTr("Предпросмотр")
                visible: !!editor.rootId && !!editor.currentTransaction
                enabled: !editor.pending && !!reason.text
                onClicked: editor.previewChange({
                    kind:changeType.currentValue, accounting_date:accountingDate.text,
                    description:description.text, postings:editor.serializeLines(), reason:reason.text
                })
            }
            Button {
                text: qsTr("Подтвердить")
                visible: !!editor.rootId && !!editor.currentTransaction
                enabled: !editor.pending && !!editor.preparedDraft && editor.closedPeriods.length === 0
                onClicked: editor.request("ledger_manual_confirm", {draft:editor.preparedDraft})
            }
            Button {
                text: qsTr("Провести")
                visible: !editor.rootId
                enabled: !editor.pending && postingLines.count >= 2
                onClicked: editor.request("ledger_manual_create", {
                    accounting_date:accountingDate.text, description:description.text, postings:editor.serializeLines()
                })
            }
        }
        Repeater {
            model: editor.closedPeriods
            Button {
                required property string modelData
                text: qsTr("Переоткрыть период %1").arg(modelData)
                enabled: !editor.pending
                onClicked: editor.request("ledger_manual_reopen", {period:modelData})
            }
        }
        Label { visible: text.length > 0; text: editor.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }
}
