import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: page
    required property var desktop
    property int serial: 0
    property string pending: ""
    property string notice: ""
    property var books: []
    property string bookId: ""
    property var accounts: []
    property var journal: []
    property string journalAccountId: ""
    property var bankEntries: []
    property string statementConnection: ""
    property string transactionId: ""
    property string bankEntryId: ""
    property string requestedBankEntryId: ""
    property var sources: []
    property var report: null
    readonly property var transaction: journal.find(row => row.id === transactionId) || null
    readonly property var journalAccount: accounts.find(row => row.id === journalAccountId) || null
    readonly property var visibleJournal: journalAccountId
        ? journal.filter(row => row.postings.some(posting => posting.account_id === journalAccountId))
        : journal
    readonly property var bankEntry: bankEntries.find(row => row.id === bankEntryId) || null
    readonly property var moneyAccounts: accounts.filter(row => !row.archived_at &&
        row.accounting_start_date && (row.account_type === "asset" || row.account_type === "liability"))

    function request(action, args) {
        pending = "ledger-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, Object.assign({book:bookId}, args))
    }

    function chooseBook(id) {
        bookId = id
        transactionId = ""
        journalAccountId = ""
        bankEntryId = ""
        sources = []
        report = null
        reload()
    }

    function reload() {
        request("ledger_state", {connection:statementConnection})
    }

    function showBankResult(connection, entryId = "") {
        requestedBankEntryId = entryId
        statementConnection = connection
        sections.setCurrentIndex(bankTab.TabBar.index)
        if (!pending.endsWith("-ledger_books"))
            reload()
    }

    function showBankEntry(entryId) {
        showBankResult("", entryId)
    }

    function openTransaction(row) {
        transactionId = row.id
        sources = []
        transactionDialog.open()
        request("ledger_sources", {transaction:transactionId})
    }

    function openAccountJournal(accountId) {
        journalAccountId = accountId
        sections.setCurrentIndex(journalTab.TabBar.index)
    }

    function openManualChange(row) {
        transactionDialog.close()
        manualEditor.start(row)
    }

    function openBankEntry() {
        if (bankEntry)
            bankDetail.start(bankEntry)
    }

    function reconcile(source) {
        request("ledger_reconcile", {posting:source.posting_id, entry:source.entry.id})
    }

    function money(amount) {
        return qsTr("%1 ₽").arg((Number(amount || 0) / 100).toLocaleString(Qt.locale(), 'f', 2))
    }

    Component.onCompleted: request("ledger_books", {})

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
            if (request.endsWith("-ledger_books")) {
                page.books = data
                if (!page.books.some(row => row.id === page.bookId))
                    page.bookId = page.books.length ? page.books[0].id : ""
                page.reload()
            } else if (request.endsWith("-ledger_create_book")) {
                page.bookId = data.id
                page.request("ledger_books", {})
            } else if (request.endsWith("-ledger_state")) {
                page.accounts = data.accounts
                page.journal = data.journal
                page.bankEntries = data.bank_entries
                if (page.requestedBankEntryId) {
                    page.bankEntryId = page.requestedBankEntryId
                    page.requestedBankEntryId = ""
                    if (page.bankEntry)
                        page.openBankEntry()
                    else
                        page.notice = qsTr("Строка выписки не найдена")
                } else if (!page.bankEntry) {
                    page.bankEntryId = page.bankEntries.length ? page.bankEntries[0].id : ""
                }
            } else if (request.endsWith("-ledger_sources")) {
                page.sources = data
            } else if (request.endsWith("-ledger_reconcile")) {
                page.request("ledger_sources", {transaction:page.transactionId})
            } else if (request.endsWith("-ledger_report")) {
                page.report = data
            } else {
                page.reload()
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12

        RowLayout {
            ComboBox {
                Layout.fillWidth: true
                model: page.books
                textRole: "name"
                valueRole: "id"
                currentIndex: page.books.findIndex(row => row.id === page.bookId)
                onActivated: page.chooseBook(currentValue)
                Accessible.name: qsTr("Книга")
                enabled: !page.pending
            }
            Button { text: qsTr("Новая книга"); enabled: !page.pending; onClicked: addBook.open() }
            Button { text: qsTr("Обновить"); enabled: !page.pending; onClicked: page.request("ledger_books", {}) }
        }

        TabBar {
            id: sections
            Layout.fillWidth: true
            TabButton { id: journalTab; text: qsTr("Журнал") }
            TabButton { id: bankTab; text: qsTr("Выписка") }
            TabButton {
                id: accountsTab
                objectName: "ledgerAccountsTab"
                text: qsTr("Счета")
            }
            TabButton { text: qsTr("Отчёт") }
        }

        StackLayout {
            currentIndex: sections.currentIndex
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                RowLayout {
                    visible: !!page.journalAccountId
                    Layout.fillWidth: true
                    Button {
                        objectName: "ledgerJournalBack"
                        text: qsTr("К счетам")
                        onClicked: sections.setCurrentIndex(accountsTab.TabBar.index)
                    }
                    Label {
                        objectName: "ledgerJournalFilter"
                        text: qsTr("Счёт: %1").arg(page.journalAccount?.name ?? page.journalAccountId)
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                    }
                    Button {
                        objectName: "ledgerJournalClear"
                        text: qsTr("Снять фильтр")
                        onClicked: page.journalAccountId = ""
                    }
                }
                Button {
                    text: qsTr("Новая ручная транзакция")
                    enabled: !!page.bookId && !page.pending
                    onClicked: page.openManualChange(null)
                }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ListView {
                        objectName: "ledgerJournalList"
                        model: page.visibleJournal
                        delegate: ItemDelegate {
                            required property var modelData
                            width: ListView.view.width
                            text: qsTr("%1 · %2").arg(modelData.accounting_date).arg(modelData.description)
                            highlighted: modelData.id === page.transactionId
                            enabled: !page.pending
                            onClicked: page.openTransaction(modelData)
                        }
                    }
                }
            }

            ColumnLayout {
                Button {
                    text: qsTr("Показать все выписки")
                    visible: !!page.statementConnection
                    enabled: !page.pending
                    onClicked: page.showBankResult("")
                }
                RowLayout {
                    ComboBox {
                        id: banks
                        Layout.fillWidth: true
                        model: page.bankEntries.map(row => ({id:row.id,
                            label:qsTr("%1 · %2 · %3").arg(row.accounting_date)
                                .arg(row.counterparty_name || row.external_key).arg(page.money(row.signed_amount_minor))}))
                        textRole: "label"
                        valueRole: "id"
                        currentIndex: page.bankEntries.findIndex(row => row.id === page.bankEntryId)
                        onActivated: page.bankEntryId = currentValue
                        Accessible.name: qsTr("Строка выписки")
                    }
                    Button {
                        text: qsTr("Подробнее")
                        enabled: !!page.bankEntry && !page.pending
                        onClicked: page.openBankEntry()
                    }
                    Button {
                        text: qsTr("Провести")
                        enabled: page.bookId.length > 0 && !!page.bankEntry && !page.pending
                        onClicked: page.request("ledger_post", {entry:page.bankEntryId})
                    }
                }
                RowLayout {
                    ComboBox {
                        id: bankMapping
                        Layout.fillWidth: true
                        model: page.moneyAccounts
                        textRole: "name"
                        valueRole: "id"
                        Accessible.name: qsTr("Денежный счёт книги")
                    }
                    Button {
                        text: qsTr("Сопоставить счёт")
                        enabled: !!page.bankEntry && !!bankMapping.currentValue && !page.pending
                        onClicked: page.request("ledger_map", {
                            bank_account:page.bankEntry.bank_account_id, account:bankMapping.currentValue
                        })
                    }
                }
                Item { Layout.fillHeight: true }
            }

            ColumnLayout {
                Button { text: qsTr("Новый счёт"); enabled: !!page.bookId && !page.pending; onClicked: addAccount.open() }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ListView {
                        model: page.accounts
                        delegate: RowLayout {
                            id: accountRow
                            required property var modelData
                            width: ListView.view.width
                            Label {
                                Layout.fillWidth: true
                                text: accountRow.modelData.archived_at
                                    ? qsTr("%1 · архив").arg(accountRow.modelData.name) : accountRow.modelData.name
                            }
                            Button {
                                objectName: "ledgerOpenJournal-" + accountRow.modelData.id
                                text: qsTr("Открыть журнал")
                                enabled: !page.pending
                                onClicked: page.openAccountJournal(accountRow.modelData.id)
                            }
                            Button {
                                text: qsTr("Архивировать")
                                visible: !accountRow.modelData.archived_at && !!accountRow.modelData.accounting_start_date
                                enabled: !page.pending
                                onClicked: page.request("ledger_archive_account", {account:accountRow.modelData.id})
                            }
                        }
                    }
                }
            }

            ColumnLayout {
                RowLayout {
                    TextField { id: reportStart; placeholderText: qsTr("Начало, ГГГГ-ММ-ДД"); Layout.fillWidth: true }
                    TextField { id: reportEnd; placeholderText: qsTr("Конец, ГГГГ-ММ-ДД"); Layout.fillWidth: true }
                    Button {
                        text: qsTr("Показать расходы")
                        enabled: !!page.bookId && reportStart.text.length > 0 && reportEnd.text.length > 0 && !page.pending
                        onClicked: page.request("ledger_report", {from:reportStart.text, to:reportEnd.text})
                    }
                }
                Label {
                    visible: !!page.report
                    text: page.report ? qsTr("Всего: %1").arg(page.money(page.report.total_minor)) : ""
                }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ListView {
                        model: page.report ? page.report.accounts : []
                        delegate: ItemDelegate {
                            required property var modelData
                            width: ListView.view.width
                            text: qsTr("%1 · %2").arg(modelData.account_name).arg(page.money(modelData.amount_minor))
                        }
                    }
                }
            }
        }

        Label { visible: text.length > 0; text: page.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }

    ManualTransactionDialog {
        id: manualEditor
        objectName: "ledgerManualEditor"
        desktop: page.desktop
        bookId: page.bookId
        accounts: page.accounts
        journal: page.journal
        hostWidth: page.width
        hostHeight: page.height
        onChanged: page.reload()
    }

    LedgerBankDialog {
        id: bankDetail
        objectName: "ledgerBankDetail"
        desktop: page.desktop
        bookId: page.bookId
        accounts: page.accounts
        bankEntries: page.bankEntries
        hostWidth: page.width
        hostHeight: page.height
        onChanged: page.reload()
    }

    ModalDialog {
        id: addBook
        width: Math.min(430, page.width - 24)
        title: qsTr("Новая книга")
        standardButtons: Dialog.Save | Dialog.Cancel
        onAccepted: page.request("ledger_create_book", {name:bookName.text})
        contentItem: TextField { id: bookName; placeholderText: qsTr("Название") }
    }

    ModalDialog {
        id: addAccount
        width: Math.min(450, page.width - 24)
        title: qsTr("Новый счёт")
        standardButtons: Dialog.Save | Dialog.Cancel
        onAccepted: page.request("ledger_create_account", {
            name:accountName.text, account_type:accountType.currentValue,
            starts_on:accountDate.text, opening_minor:accountOpening.text
        })
        contentItem: ColumnLayout {
            TextField { id: accountName; placeholderText: qsTr("Название"); Layout.fillWidth: true }
            ComboBox {
                id: accountType
                Layout.fillWidth: true
                textRole: "label"
                valueRole: "id"
                model: [
                    {id:"asset", label:qsTr("Актив")},
                    {id:"liability", label:qsTr("Обязательство")},
                    {id:"expense", label:qsTr("Расходы")},
                    {id:"income", label:qsTr("Доходы")},
                    {id:"equity", label:qsTr("Капитал")}
                ]
            }
            TextField { id: accountDate; placeholderText: qsTr("Дата начала, ГГГГ-ММ-ДД"); Layout.fillWidth: true }
            TextField { id: accountOpening; placeholderText: qsTr("Начальный остаток в копейках"); Layout.fillWidth: true }
        }
    }

    ModalDialog {
        id: transactionDialog
        width: Math.min(580, page.width - 24)
        height: Math.min(440, page.height - 24)
        title: page.transaction ? page.transaction.description : qsTr("Транзакция")
        standardButtons: Dialog.Close
        contentItem: ScrollView {
            ColumnLayout {
                width: transactionDialog.availableWidth
                Button {
                    text: qsTr("История и исправления")
                    visible: !!page.transaction && (page.transaction.transaction_kind === "manual" || !!page.transaction.manual_root_id)
                    enabled: !page.pending
                    onClicked: page.openManualChange(page.transaction)
                }
                Label { text: page.transaction ? page.transaction.accounting_date : "" }
                Repeater {
                    model: page.transaction ? page.transaction.postings : []
                    Label {
                        required property var modelData
                        readonly property var account: page.accounts.find(row => row.id === modelData.account_id)
                        text: qsTr("%1 · %2 · %3")
                            .arg(modelData.side === "debit" ? qsTr("Дебет") : qsTr("Кредит"))
                            .arg(account ? account.name : modelData.account_id)
                            .arg(page.money(modelData.amount_minor))
                    }
                }
                Repeater {
                    model: page.sources
                    RowLayout {
                        id: source
                        required property var modelData
                        Label {
                            Layout.fillWidth: true
                            text: qsTr("Выписка %1 · %2").arg(source.modelData.entry.accounting_date)
                                .arg(page.money(source.modelData.entry.signed_amount_minor))
                        }
                        Button {
                            text: source.modelData.reconciled_at ? qsTr("Сверено") : qsTr("Отметить сверенным")
                            enabled: !source.modelData.reconciled_at && !page.pending
                            onClicked: page.reconcile(source.modelData)
                        }
                    }
                }
                Label { visible: text.length > 0; text: page.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
            }
        }
    }
}
