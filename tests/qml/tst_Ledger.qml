import QtQuick
import QtTest
import "../../qml" as Belladona

Item {
    width: 900
    height: 630

    QtObject {
        id: app
        property int reconciled: 0
        property string matchDecision: ""
        property string connectionFilter: ""
        signal reply(string request, var data, string error)

        function command(request, action, args) {
            Qt.callLater(() => {
                if (action === "ledger_books")
                    reply(request, [{id:"book", name:"Дом"}], "")
                else if (action === "ledger_state") {
                    connectionFilter = args.connection
                    reply(request, {
                        accounts:[{id:"cash", name:"Банк"}, {id:"wallet", name:"Кошелёк"}],
                        bank_entries:[
                            {id:"row", bank_account_id:"account", accounting_date:"2026-03-28", signed_amount_minor:-25000},
                            {id:"linked", bank_account_id:"account", accounting_date:"2026-03-29", signed_amount_minor:-15000}
                        ],
                        journal:[
                            {id:"tx", description:"Покупка", accounting_date:"2026-03-28", transaction_kind:"manual",
                                postings:[{account_id:"cash", side:"credit", amount_minor:25000}]},
                            {id:"other", description:"Наличные", accounting_date:"2026-03-29", transaction_kind:"manual",
                                postings:[{account_id:"wallet", side:"credit", amount_minor:5000}]}
                        ]
                    }, "")
                } else if (action === "ledger_bank_review")
                    reply(request, {origins:[], cards:[], allocations:[], matches: matchDecision ? [] : [{
                        manual_transaction_id:"manual", manual_date:"2026-03-28", manual_signed_minor:-24000,
                        statement_date:"2026-03-28", statement_signed_minor:-25000
                    }]}, "")
                else if (action === "ledger_bank_resolve") {
                    if (args.entry === "row" && args.transaction === "manual")
                        matchDecision = args.decision
                    reply(request, null, "")
                }
                else if (action === "ledger_manual_history")
                    reply(request, [{revision:1, transaction_id:"tx"}], "")
                else if (action === "ledger_manual_preview")
                    reply(request, {draft:"approved-draft", preview:{closed_period_ids:[], reversal_date:"2026-04-04",
                        reversal_postings:[{account_id:"cash", side:"debit", amount_minor:25000}]}}, "")
                else if (action === "ledger_sources")
                    reply(request, [{
                        posting_id:"posting", reconciled_at:reconciled || null,
                        entry:{id:"row", accounting_date:"2026-03-28", signed_amount_minor:-25000}
                    }], "")
                else if (action === "ledger_reconcile") {
                    if (args.book === "book" && args.posting === "posting" && args.entry === "row")
                        ++reconciled
                    reply(request, null, "")
                }
            })
        }
    }

    Belladona.LedgerPage { id: page; desktop: app; anchors.fill: parent }

    TestCase {
        name: "Книга"
        when: windowShown

        function test_bank_result_selects_the_source_filter() {
            tryCompare(page, "bankEntryId", "row")
            page.showBankResult("ofx-source")
            tryCompare(app, "connectionFilter", "ofx-source")
            compare(page.bankEntryId, "row")
        }

        function test_opens_the_account_journal_and_returns_to_accounts() {
            const accountsTab = findChild(page, "ledgerAccountsTab")
            verify(accountsTab)
            mouseClick(accountsTab)
            const accountJournal = () => findChild(page, "ledgerOpenJournal-cash")
            tryVerify(() => !!accountJournal() && accountJournal().visible)
            mouseClick(accountJournal())

            const journal = findChild(page, "ledgerJournalList")
            tryCompare(journal, "count", 1)
            compare(journal.itemAtIndex(0).text, "2026-03-28 · Покупка")
            const filter = findChild(page, "ledgerJournalFilter")
            verify(filter.visible)
            verify(filter.text.includes("Банк"))

            const back = findChild(page, "ledgerJournalBack")
            verify(waitForRendering(back))
            mouseClick(back)
            tryVerify(() => accountJournal().visible)
            mouseClick(accountJournal())
            const clear = findChild(page, "ledgerJournalClear")
            verify(waitForRendering(clear))
            mouseClick(clear)
            tryCompare(journal, "count", 2)
            verify(!filter.visible)
        }

        function test_keeps_the_manual_payment_separate() {
            tryCompare(page, "bankEntryId", "row")
            page.openBankEntry()
            const dialog = findChild(page, "ledgerBankDetail")
            tryVerify(() => dialog.matches.length === 1)
            dialog.resolve("separate")
            tryCompare(app, "matchDecision", "separate")
            tryVerify(() => dialog.matches.length === 0)
            dialog.close()
        }

        function test_previews_a_manual_reversal() {
            tryVerify(() => page.journal.length === 2)
            page.openManualChange(page.journal[0])
            const dialog = findChild(page, "ledgerManualEditor")
            tryVerify(() => dialog.history.length === 1)
            dialog.previewChange({kind:"cancel", accounting_date:"2026-04-04", reason:"Проверка"})
            tryVerify(() => dialog.preview !== null)
            compare(dialog.preview.reversal_postings[0].amount_minor, 25000)
            compare(dialog.preparedDraft, "approved-draft")
            dialog.close()
        }

        function test_opens_linked_bank_entry_by_id_after_loading() {
            page.showBankResult("ofx-source")
            tryCompare(app, "connectionFilter", "ofx-source")
            page.showBankEntry("linked")
            tryCompare(app, "connectionFilter", "")
            const dialog = findChild(page, "ledgerBankDetail")
            tryCompare(dialog, "visible", true)
            compare(dialog.operation.id, "linked")
            dialog.close()
        }

        function test_reconciles_source_and_retains_selected_transaction() {
            tryVerify(() => page.journal.length === 2)
            page.openTransaction(page.journal[0])
            tryVerify(() => page.sources.length === 1)
            page.reconcile(page.sources[0])
            tryCompare(app, "reconciled", 1)
            tryVerify(() => page.sources[0].reconciled_at === 1)
            compare(page.transactionId, "tx")
        }
    }
}
