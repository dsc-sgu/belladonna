import QtQuick
import QtTest
import "../../qml" as Belladona

Item {
    width: 900
    height: 630

    QtObject {
        id: app
        property int confirms: 0
        property var savedLinks: []
        property var savedAdvance: null
        signal reply(string request, var data, string error)

        function command(request, action, args) {
            Qt.callLater(() => {
                if (action === "economy_state")
                    reply(request, {
                        purchases: [{id:"purchase", title:"Продукты", revision:1, evidence:[]}],
                        payments: [{id:"payment", paid_on:"2026-03-01", remaining_minor:70000, revision:1}],
                        obligations: [{id:"debt", remaining_minor:20000, revision:2}]
                    }, "")
                else if (action === "economy_advance_state")
                    reply(request, {
                        advances:[{id:"prepayment", counterparty_id:"party", direction:"outgoing", currency_code:"RUB",
                            paid_on:"2026-03-01", remaining_minor:100000, revision:1}],
                        counterparties:[{id:"party", name:"Магазин"}], payments:[],
                        obligations:[{id:"debt", counterparty_id:"party", direction:"payable", currency_code:"RUB",
                            remaining_minor:20000, revision:2}]
                    }, "")
                else if (action === "economy_advance_apply") {
                    savedAdvance = args
                    reply(request, {advance:{id:"prepayment", remaining_minor:80000},
                        obligation:{remaining_minor:0}}, "")
                }
                else if (action === "economy_link_evidence") {
                    savedLinks = args.evidence
                    reply(request, {id:"purchase", revision:2, evidence:savedLinks}, "")
                } else if (action === "economy_preview")
                    reply(request, {draft:"once", remaining_payment_minor:50000, payment_id:"payment"}, "")
                else if (action === "economy_confirm") {
                    ++confirms
                    reply(request, null, "Запись изменилась после открытия")
                }
            })
        }
    }

    Belladona.EconomyPage { id: page; desktop: app; anchors.fill: parent }

    Belladona.AdvancePanel { id: advance; desktop: app; visible: false }

    TestCase {
        name: "Покупки и погашение"
        when: windowShown

        function test_advance_application_displays_both_balances() {
            advance.reload()
            tryCompare(advance, "advanceId", "prepayment")
            findChild(advance, "advanceMode").currentIndex = 1
            findChild(advance, "advanceDate").text = "2026-03-04"
            findChild(advance, "advanceAmount").text = "20000"
            advance.submit()
            tryVerify(() => advance.result !== null)
            compare(app.savedAdvance.amount_minor, "20000")
            compare(advance.result.advance.remaining_minor, 80000)
            compare(advance.result.obligation.remaining_minor, 0)
        }

        function test_keeps_the_draft_after_a_conflicting_confirmation() {
            tryCompare(page, "paymentId", "payment")
            page.previewSettlement("20000")
            tryVerify(() => page.settlementDraft !== null)
            compare(page.settlementPreview.remaining_payment_minor, 50000)
            page.confirmSettlement()
            tryCompare(app, "confirms", 1)
            tryCompare(page, "notice", "Запись изменилась после открытия")
            compare(page.settlementDraft, "once")
        }

        function test_links_selected_document_positions() {
            tryCompare(page, "purchaseId", "purchase")
            page.openDocument({receipt:{id:"receipt"}, items:[{id:"cheese", title:"Сыр"}, {id:"bread", title:"Хлеб"}]})
            page.toggleItem("cheese", true)
            page.toggleItem("bread", true)
            page.linkEvidence()
            tryVerify(() => app.savedLinks.length === 2)
            compare(app.savedLinks[0].id, "cheese")
            compare(app.savedLinks[1].id, "bread")
        }
    }
}
