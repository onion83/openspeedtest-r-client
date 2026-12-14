#!/usr/bin/env bash

set -e

PROJECT_NAME="openspeedtest-r-client"
VERSION=$(grep '^version = ' Cargo.toml | sed 's/version = "\(.*\)"/\1/')
BUILD_DIR="_release"
LOGS_DIR="${BUILD_DIR}/_logs"
MAX_JOBS=3

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR"
mkdir -p "$LOGS_DIR"

echo "🚀 开始编译 5 个目标平台..."
echo ""

# 获取编译方法
get_build_method() {
    local target=$1
    case "$target" in
        *"apple-darwin")
            echo "cargo"
            ;;
        *)
            echo "zigbuild"
            ;;
    esac
}

# 并行编译函数
build_target_async() {
    local target=$1
    local method=$(get_build_method "$target")
    local log_file="${LOGS_DIR}/${target}.log"

    {
        echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
        echo "📦 目标: ${target}"
        echo "🔧 方法: ${method}"
        echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"

        rustup target add "$target" 2>/dev/null || true

        # 根据方法选择编译命令
        local build_cmd
        if [[ "$method" == "zigbuild" ]]; then
            build_cmd="cargo zigbuild --release --target $target"
        else
            build_cmd="cargo build --release --target $target"
        fi

        if $build_cmd 2>&1; then
            cd "target/${target}/release"

            if [[ "$target" == *"windows"* ]]; then
                # Windows 平台
                if [[ -f "${PROJECT_NAME}.exe" ]]; then
                    zip -q "${PROJECT_NAME}-v${VERSION}-${target}.zip" "${PROJECT_NAME}.exe"
                    mv *.zip "../../../${BUILD_DIR}/"
                    echo "✅ 成功: ${target}"
                else
                    echo "❌ 找不到可执行文件: ${PROJECT_NAME}.exe"
                fi
            else
                # Unix 平台
                if [[ -f "${PROJECT_NAME}" ]]; then
                    tar czf "${PROJECT_NAME}-v${VERSION}-${target}.tar.gz" "${PROJECT_NAME}"
                    mv *.tar.gz "../../../${BUILD_DIR}/"
                    echo "✅ 成功: ${target}"
                else
                    echo "❌ 找不到可执行文件: ${PROJECT_NAME}"
                fi
            fi

            cd - > /dev/null
        else
            echo "❌ 编译失败: ${target}"
        fi
    } > "$log_file" 2>&1 &
}

# 定义目标列表
TARGETS=(
    #"x86_64-unknown-linux-musl"
    #"aarch64-unknown-linux-musl"
    #"x86_64-pc-windows-gnu"
    #"x86_64-apple-darwin"
    "aarch64-apple-darwin"
)

# 启动并行任务
for target in "${TARGETS[@]}"; do
    while [[ $(jobs -r | wc -l) -ge $MAX_JOBS ]]; do
        sleep 1
    done
    build_target_async "$target"
done

# 等待所有任务完成
wait

# 显示编译结果
echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "📊 编译结果汇总"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
for target in "${TARGETS[@]}"; do
    if [[ -f "${LOGS_DIR}/${target}.log" ]]; then
        # 提取最后一行状态
        status=$(tail -1 "${LOGS_DIR}/${target}.log")
        echo "$status"
    fi
done
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"

# 生成校验和
if ls "$BUILD_DIR"/*.{tar.gz,zip} 1> /dev/null 2>&1; then
    echo ""
    echo "🔐 生成 SHA256 校验和..."
    cd "$BUILD_DIR"
    shasum -a 256 *.tar.gz *.zip 2>/dev/null > SHA256SUMS.txt || true
    cd - > /dev/null
fi

# 显示生成的文件
echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "📦 生成的文件"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
if [[ -d "$BUILD_DIR" ]]; then
    ls -lh "$BUILD_DIR" | grep -v "^total" | grep -v "_logs" || echo "  (空)"
fi
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo ""
echo "✨ 完成！所有文件已保存到: ${BUILD_DIR}/"
echo ""
echo "💡 提示: 查看详细日志请运行: cat ${LOGS_DIR}/<target>.log"
