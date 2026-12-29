// Standalone parser regression test. No recording, window or model required.
// c++ -std=c++20 app/qa/assistant_markdown.cpp -o /tmp/ask-md && /tmp/ask-md
#include <algorithm>
#include <cassert>
#include <string>
#include <utility>
#include <vector>
using std::wstring;
using std::vector;
#define LIFEOS_MARKDOWN_TEST
#include "../native/assistant_markdown.h"

using Md=AskMarkdown;
int main(){
    const wstring sample=L"## **能确认的**\r\n\r\n- 打开 **Chrome** 和 `BACKGROUND.cmd`。\n"
                         L"  2. 下一轮\n> 对话内容无法核实。\n\n---\n\n"
                         L"| 来源 | 状态 |\n|:---|---:|\n| `a|b` | \\| |\n\n"
                         L"```rust\nlet n = arr[1];\n    **literal**\n```\n";
    auto list=Md::parse(sample);
    using M=Md;
    assert(list.size()==8);
    assert(list[0].kind==M::Heading&&list[0].cells[0].value==L"能确认的");
    assert(list[1].kind==M::Bullet&&list[1].cells[0].value==L"打开 Chrome 和 BACKGROUND.cmd。");
    assert(list[1].cells[0].spans.size()==2&&list[1].cells[0].spans[1].style==M::Mono);
    assert(list[2].kind==M::Bullet&&list[2].label==L"2."&&list[2].indent>0);
    assert(list[3].kind==M::Quote&&list[4].kind==M::Rule);
    assert(list[5].kind==M::Head&&list[6].kind==M::Row&&list[6].cells.size()==2);
    assert(list[6].cells[0].value==L"a|b"&&list[6].cells[1].value==L"|");
    assert(list[7].kind==M::Code&&list[7].label==L"rust"&&list[7].key==L"let n = arr[1];\n    **literal**");
    auto source=M::anchored(L"**查找** [1] \ufdd0",{{6,0},{6,2},{22,1}});
    auto swapped=M::parse(M::anchored(L"- 第一处。\n- 第二处。",{{13,1},{6,0}}));
    assert(swapped.size()==2&&swapped.front().cells.front().spans.at(0).ref==0&&
           swapped.back().cells.front().spans.at(0).ref==1);
    auto response=M::parse(source);
    auto& c=response.at(0).cells.at(0);
    assert(c.value==L"查找\ufffc\ufffc [1] \ufffd");
    assert(c.spans.size()==3&&c.spans[1].ref==0&&c.spans[2].ref==2);
    assert(M::parse(L"[参考](https://example.invalid/)").at(0).cells.at(0).value==L"参考 (https://example.invalid/)");
    assert(M::parse(L"~~旧版~~").at(0).cells.at(0).spans.at(0).style==M::Strike);
    assert(M::parse(L"标题 **未闭合").at(0).cells.at(0).value==L"标题 未闭合");
    assert(M::parse(L"```rust\nfn main() {").at(0).key==L"fn main() {");
    assert(M::parse(L"\n\t").empty());
    auto huge=M::parse(L"\n"+wstring(12000,L'字'));
    assert(huge[0].cells[0].value.size()==12000);
    for(size_t i=0;i<=sample.size();++i){
        auto result=M::parse(M::anchored(sample.substr(0,i),{{i,1}}));
        for(const auto& block:result)for(const auto& cell:block.cells){
            for(const auto& s:cell.spans)assert(s.len>0&&s.start+s.len<=cell.value.size());
        }
    }
}
